use super::bounds::read_u32_le;
use super::server::RmServer;
use crate::gpu::gsp_pointer_controls;
use crate::gpu::gsp_rpc::func as gsp_func;
use crate::gpu::gsp_rpc::GspAbiVersion;
use crate::gpu::gsp_rpc::MSG_PAGE_BYTES;
use crate::gpu::gsp_rpc::RPC_HEADER_BYTES;
use crate::gpu::gsp_transport::recv_rpc_reassembled_620;
use crate::gpu::gsp_transport::send_rpc_fragmented_620;
use crate::gpu::gsp_transport::GspBootHost;
use crate::gpu::gsp_transport::RingIndices;
use crate::gpu::gsp_transport::PRIMARY_QUEUE_ID;
use crate::gpu::ProbedIdentity;
use nv_win_abi::wddm::esc_id;
use nv_win_abi::wddm::EscapeHeader;
use nv_win_abi::wddm::NativeEscapeOp;
use nv_win_abi::wddm::NvlEscapeHeader;
use nv_win_abi::wddm::RmControlInlineHeader;
use nv_win_abi::wddm::NVL_ESC_HEADER_BYTES;
use nv_win_abi::wddm::NVL_ESC_SIGNATURE;
use nv_win_abi::wddm::NVWIN_ESCAPE_MAGIC;
use nv_win_abi::NvStatus;
use nv_win_abi::Wire;
use nv_win_abi::DRIVER_VERSION;

/// Stateless/top-level escape entry point for `DxgkDdiEscape` (dispatches both `NVDA` and `NVWN`).
/// Live GSP-RM RPC transport hook used by `RmServer` when GSP-RM is online.
pub trait GspRpcForwarder {
    /// Sends an RPC `function` with in/out `payload` over the GSP-RM ring and returns
    /// the RPC's `NvStatus` result, updating `payload` in-place with the reply bytes.
    fn forward_rpc(&mut self, function: u32, payload: &mut [u8]) -> Result<NvStatus, NvStatus>;
}

/// Concrete `#![forbid(unsafe_code)]` GSP-RM ring forwarder built over `send_rpc_fragmented_620`
/// and `recv_rpc_reassembled_620` (`CONTINUATION_RECORD` `0x47` capable).
pub struct GspRingForwarder<'a, H: GspBootHost> {
    pub host: &'a mut H,
    pub indices: &'a mut RingIndices,
    pub cmdq_ring: &'a mut [u8],
    pub msgq_ring: &'a mut [u8],
    pub scratch: &'a mut [u8],
    pub max_rpc_bytes: usize,
    pub max_poll_iters: u32,
}

impl<H: GspBootHost> GspRpcForwarder for GspRingForwarder<'_, H> {
    #[inline(never)]
    fn forward_rpc(&mut self, function: u32, payload: &mut [u8]) -> Result<NvStatus, NvStatus> {
        let max_chunk = self
            .max_rpc_bytes
            .max(RPC_HEADER_BYTES + 64)
            .min(MSG_PAGE_BYTES.saturating_sub(0x38));
        let (start_seq, _pkts) = send_rpc_fragmented_620(
            self.host,
            self.indices,
            PRIMARY_QUEUE_ID,
            self.cmdq_ring,
            self.scratch,
            function,
            payload,
            0,
            max_chunk,
        )?;
        self.host.step_device(self.cmdq_ring, self.msgq_ring);
        for _ in 0..self.max_poll_iters.max(1) {
            match recv_rpc_reassembled_620(
                self.host,
                self.indices,
                PRIMARY_QUEUE_ID,
                self.msgq_ring,
                self.scratch,
                function,
                start_seq,
                payload,
            ) {
                Ok((st, _n)) => return Ok(st),
                Err(NvStatus::TIMEOUT) => {
                    self.host.step_device(self.cmdq_ring, self.msgq_ring);
                }
                Err(e) => return Err(e),
            }
        }
        Err(NvStatus::TIMEOUT)
    }
}

/// Dispatches an REA-verified 48-byte `NvlEscapeHeader` packet in-place, optionally forwarding
/// flat `RM_ALLOC`/`RM_CONTROL`/`RM_FREE`/`MAP_MEMORY_DMA`/`UNMAP_MEMORY_DMA` over live GSP-RM.
#[inline(never)]
pub fn dispatch_nvl_escape_with_gsp(
    server: &mut RmServer,
    identity: Option<ProbedIdentity>,
    mut gsp: Option<&mut dyn GspRpcForwarder>,
    buf: &mut [u8],
) -> Result<usize, NvStatus> {
    if buf.len() < NVL_ESC_HEADER_BYTES {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let hdr = NvlEscapeHeader::decode(&buf[..NVL_ESC_HEADER_BYTES])
        .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    if !hdr.is_valid_signature() {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let total_size = hdr.size as usize;
    if total_size < NVL_ESC_HEADER_BYTES || total_size > buf.len() {
        return Err(NvStatus::INVALID_ARGUMENT);
    }

    let abi = identity.map_or(GspAbiVersion::R620, |id| id.gsp_abi);

    // First execute local state/unlock handling so client/object tables remain authoritative.
    let written = server.dispatch_nvl_escape(identity, buf)?;

    // If a live GSP-RM ring is online, forward only allowlisted flat
    // read-only controls (F2) — and only when local ownership validation
    // did not reject the caller and the operator gate allows a live
    // touch. `RM_ALLOC_INLINE`/`RM_FREE`/`MAP_MEMORY_DMA` payloads carry
    // user-supplied handles that cannot be proven caller-owned on
    // GSP-RM, so they are never forwarded verbatim (default-deny); the
    // local `RmServer` tables above remain authoritative.
    if let Some(ref mut fwd) = gsp {
        let payload = &mut buf[NVL_ESC_HEADER_BYTES..total_size]; // panic-audit: guarded(total_size at most buffer length check above)
        if hdr.escape_id == esc_id::RM_CONTROL_INLINE
            && payload.len() >= RmControlInlineHeader::SIZE
        {
            let decoded = RmControlInlineHeader::decode(&payload[..RmControlInlineHeader::SIZE]);
            if let Ok(mut ch) = decoded {
                // Never forward on an ownership rejection, and
                // never forward non-allowlisted (mutating,
                // pointer-bearing, or unknown) commands.
                let local_answered = ch.status == NvStatus::OK.0;
                let ownership_rejected = ch.status == NvStatus::INVALID_CLIENT.0
                    || ch.status == NvStatus::OBJECT_NOT_FOUND.0;
                if !local_answered
                    && !ownership_rejected
                    && gsp_pointer_controls::forwards_flat(abi, ch.cmd)
                    && server.gsp_forward_gate_allows()
                {
                    let need = RmControlInlineHeader::SIZE + ch.params_size as usize;
                    if need <= payload.len() {
                        let st = fwd.forward_rpc(
                            gsp_func::GSP_RM_CONTROL,
                            &mut payload[RmControlInlineHeader::SIZE..need], // panic-audit: guarded(need at most payload length check above)
                        )?;
                        ch.status = st.0;
                        let _ = ch.encode(&mut payload[..RmControlInlineHeader::SIZE]);
                    }
                }
            }
        }
    }
    Ok(written)
}

/// Top-level WDDM `DxgkDdiEscape` dispatcher with optional live GSP-RM RPC forwarding.
pub fn dispatch_escape_with_gsp(
    server: &mut RmServer,
    identity: Option<ProbedIdentity>,
    gsp: Option<&mut dyn GspRpcForwarder>,
    buf: &mut [u8],
) -> Result<usize, NvStatus> {
    if buf.len() < 4 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let sig = read_u32_le(buf, 0)?;
    if sig == NVL_ESC_SIGNATURE {
        dispatch_nvl_escape_with_gsp(server, identity, gsp, buf)
    } else if sig == NVWIN_ESCAPE_MAGIC {
        dispatch_native_escape(identity, buf)
    } else {
        Err(NvStatus::NOT_SUPPORTED)
    }
}

pub fn dispatch_escape(
    server: &mut RmServer,
    identity: Option<ProbedIdentity>,
    buf: &mut [u8],
) -> Result<usize, NvStatus> {
    dispatch_escape_with_gsp(server, identity, None, buf)
}

/// Dispatches an internal `nvdriver-windows` diagnostic escape buffer in-place.
pub fn dispatch_native_escape(
    identity: Option<ProbedIdentity>,
    buf: &mut [u8],
) -> Result<usize, NvStatus> {
    if buf.len() < EscapeHeader::SIZE {
        return Err(NvStatus::INVALID_ARGUMENT);
    }

    let mut hdr =
        EscapeHeader::decode(&buf[..EscapeHeader::SIZE]).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    if hdr.magic != NVWIN_ESCAPE_MAGIC {
        return Err(NvStatus::NOT_SUPPORTED);
    }

    let op = NativeEscapeOp::from_raw(hdr.op).ok_or(NvStatus::NOT_SUPPORTED)?;
    let payload = &mut buf[EscapeHeader::SIZE..];

    let written = match op {
        NativeEscapeOp::QueryVersion => {
            let n = DRIVER_VERSION.len().min(payload.len());
            payload[..n].copy_from_slice(&DRIVER_VERSION[..n]); // panic-audit: guarded(n is min of version length and payload length)
            hdr.payload_size = n as u32;
            hdr.status = NvStatus::OK.0;
            n
        }
        NativeEscapeOp::QueryChipIdentity => {
            if payload.len() < 16 {
                return Err(NvStatus::INVALID_ARGUMENT);
            }
            let Some(id) = identity else {
                hdr.status = NvStatus::OBJECT_NOT_FOUND.0;
                hdr.payload_size = 0;
                hdr.encode(&mut buf[..EscapeHeader::SIZE])
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                return Ok(EscapeHeader::SIZE);
            };
            payload[0..4].copy_from_slice(&id.boot0.to_le_bytes());
            payload[4..8].copy_from_slice(&id.boot42.to_le_bytes());
            payload[8..12].copy_from_slice(&id.boot_id.chip_id.to_le_bytes());
            payload[12..16].copy_from_slice(&(id.arch_family as u32).to_le_bytes());
            hdr.payload_size = 16;
            hdr.status = NvStatus::OK.0;
            16
        }
        NativeEscapeOp::RmAlloc | NativeEscapeOp::RmControl | NativeEscapeOp::RmFree => {
            hdr.payload_size = 0;
            hdr.status = NvStatus::NOT_SUPPORTED.0;
            0
        }
    };

    hdr.encode(&mut buf[..EscapeHeader::SIZE])
        .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    Ok(EscapeHeader::SIZE + written)
}
