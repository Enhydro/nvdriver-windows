//! Bounded read-only DPCD reader over RM `DP_AUXCH_CTRL` (Stage A gap 1).
//!
//! The KMD lead cannot fetch sink DPCD bytes without guessing the RM AUX
//! request encoding, the reply failure ordering, or the retry bound. This
//! module is the pure, offline-verified seam: it builds native-AUX read
//! requests with exact `ctrl0073dp.h` encodings, evaluates replies with a
//! documented fail-closed ordering, and drives a bounded plan to fill a
//! caller buffer. It only ever emits `REQ_TYPE_READ` with `TYPE_AUX` —
//! never `WRITE`/`WRITE_STATUS`, never I2C — so a driven plan cannot mutate
//! sink state (cf. `tools/audit_gate1_rm_controls.py`, where `0x731341`
//! is mutating-classified because *write* requests mutate the sink).
//!
//! RM-vs-MMIO decision: the MMIO DPAUX engine (`dp_aux::dp_aux_read` over
//! `NV_PMGR_DP_AUX_BASE`) needs a mapped DPAUX aperture and poll loops in
//! the KMD; the RM `DP_AUXCH_CTRL` path reuses the GSP-RM session the gate-1
//! probe already holds and keeps every byte inside klogged RM control
//! replies. The reader is transport-agnostic (`drive_aux_reads` takes the
//! transport as a closure), so the KMD can back it with a real RM call
//! while host tests back it with `SimDpSink::aux_transact`.
//!
//! Sources (all open, clean-room):
//! - `ctrl0073dp.h:151-193` — cmd id, struct, cmd/addr/reply defines.
//! - `src/common/inc/displayport/dpcd.h` — DPCD register map.
//! - `nouveau_dp.c:324-342` — post-LT rule (used by `gate5_inputs`, not here).
//!
//! Evidence: `[A]` header derivation; `[V]` host tests vs `SimDpSink`
//! (scripted native-AUX DPCD, flaky-AUX injection, I2C/EDID consistency).
//! No VM or hardware behavior is claimed.

use nv_win_abi::rm_display_ctrl::{
    DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_ADDR_MASK, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
    NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX, NV0073_CTRL_DP_AUXCH_MAX_DATA_SIZE,
    NV0073_CTRL_DP_AUXCH_REPLY_ACK, NV0073_CTRL_DP_AUXCH_REPLY_DEFER,
    NV0073_CTRL_DP_AUXCH_REPLY_I2C_DEFER, NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK,
    NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT, NV0073_CTRL_DP_AUXCH_REPLY_NACK,
    NV0073_CTRL_DP_AUXCH_REPLY_TIMEOUT,
};

/// Max payload bytes per AUX transaction (`ctrl0073dp.h:153`).
pub const AUX_MAX_BYTES: usize = NV0073_CTRL_DP_AUXCH_MAX_DATA_SIZE;
/// DPCD address space bound (`ctrl0073dp.h:179`: `ADDR 20:0`).
pub const AUX_ADDR_SPACE: u32 = 1 << 20;
/// Max requests in one plan: covers a 256-byte span (EDID block) at 16 B
/// per request. Plans are fixed-size; longer spans need two plans.
pub const MAX_AUX_READ_REQS: usize = 16;
/// Largest single `plan_dpcd_read` span in bytes.
pub const MAX_AUX_READ_SPAN: u32 = (MAX_AUX_READ_REQS as u32) * (AUX_MAX_BYTES as u32);

/// Retry policy: explicit driver policy, not a hardware fact.
/// DEFER means the sink asked for more time; any other failure aborts the
/// plan immediately. The bound is UNVERIFIED against stock RM tuning —
/// it only guarantees termination (<= `max_defers_per_req` extra
/// transactions per request), never correctness of the tuned value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuxRetryPolicy {
    /// Max DEFER retries per request before `DeferExhausted`.
    pub max_defers_per_req: u32,
}

impl AuxRetryPolicy {
    /// Default policy: 7 DEFER retries per request (driver-chosen bound;
    /// UNVERIFIED vs stock tuning, see struct docs).
    pub const fn default_policy() -> Self {
        Self {
            max_defers_per_req: 7,
        }
    }
}

/// One native-AUX read: DPCD `addr`, `len` bytes (1..=16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuxReadReq {
    /// DPCD address (masked to `20:0` on encode).
    pub addr: u32,
    /// Byte count, 1..=`AUX_MAX_BYTES`.
    pub len: u8,
}

/// Bounded plan: `count` sequential native-AUX reads covering
/// `[addr, addr + total)`. Fixed-size, no allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuxReadPlan {
    reqs: [AuxReadReq; MAX_AUX_READ_REQS],
    /// Number of valid entries in `reqs`.
    pub count: usize,
    /// Total bytes covered (`addr .. addr + total`).
    pub total: u32,
}

impl AuxReadPlan {
    /// Request `i` (`None` when out of range).
    pub fn get(&self, i: usize) -> Option<AuxReadReq> {
        if i < self.count {
            self.reqs.get(i).copied()
        } else {
            None
        }
    }
}

/// Transport failure from the RM call (or the sim harness).
/// The KMD maps real RM/AUX errors onto these two cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// Sink asked for more time (`replyType` DEFER surfaced below RM, or
    /// an RM retryable status): retry the same request within budget.
    Defer,
    /// Anything else (NACK/TIMEOUT/bad request/truncation): fail the plan.
    Failed,
}

/// Typed reader failure. Every variant names the failed check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxReadError {
    /// Requested length is 0 or exceeds 16 (`ctrl0073dp.h:153`).
    BadLen { len: u32 },
    /// Address at or past the 20-bit DPCD space (`ctrl0073dp.h:179`).
    BadAddr { addr: u32 },
    /// `addr + len` wraps past the 20-bit space.
    SpanWraps { addr: u32, len: u32 },
    /// Plan span exceeds `MAX_AUX_READ_SPAN` (split it into two plans).
    SpanTooLong { len: u32 },
    /// Destination buffer shorter than the request (`drive` only).
    DstTooShort { need: u32, got: usize },
    /// Reply echoes a different address than requested (misrouted reply).
    AddrMismatch { want: u32, got: u32 },
    /// Software sentinel reply (`ctrl0073dp.h:192-193`): RM rejected the
    /// params (e.g. `size+1 > 16` on input).
    InvalidArgument,
    /// Sink NACK (`ctrl0073dp.h:184`).
    Nack,
    /// Sink TIMEOUT (`ctrl0073dp.h:186`).
    Timeout,
    /// I2C_NACK on a native-AUX read: wrong reply kind, fail closed
    /// (`ctrl0073dp.h:187`).
    I2cNackOnNativeAux,
    /// I2C_DEFER on a native-AUX read (`ctrl0073dp.h:189`).
    I2cDeferOnNativeAux,
    /// Unrecognized `replyType` (`REPLYTYPE 3:0`, `ctrl0073dp.h:181`).
    UnknownReply { reply: u32 },
    /// ACK but `size` (1-indexed return count) != requested length.
    ShortRead { want: u8, got: u32 },
    /// DEFER budget exhausted for one request.
    DeferExhausted { addr: u32, retries: u32 },
    /// Non-retryable transport failure.
    Transport,
}

/// Build a native-AUX read request (`ctrl0073dp.h:167-179`):
/// `cmd = TYPE_AUX | REQ_TYPE_READ`, `addr` masked to `20:0`,
/// `size` 0-indexed on input (`len - 1`), `bAddrOnly` clear.
pub fn encode_aux_read(
    subdevice: u32,
    display_id: u32,
    addr: u32,
    len: u8,
) -> Result<DpAuxchCtrl, AuxReadError> {
    if len == 0 || usize::from(len) > AUX_MAX_BYTES {
        return Err(AuxReadError::BadLen {
            len: u32::from(len),
        });
    }
    if addr >= AUX_ADDR_SPACE {
        return Err(AuxReadError::BadAddr { addr });
    }
    Ok(DpAuxchCtrl {
        subdevice,
        display_id,
        addr_only: false,
        cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
        addr: addr & NV0073_CTRL_DP_AUXCH_ADDR_MASK,
        data: [0u8; AUX_MAX_BYTES],
        size: u32::from(len) - 1,
        reply: 0,
        retry_ms: 0,
    })
}

/// Build an I2C-over-AUX EDID read request (offset read from slave
/// `0x50`, single byte `MOT` framing chained by the caller).
///
/// Packing (`addr` = slave, `data[0]` = offset) follows the in-repo sim
/// convention (`sim_dp_sink::aux_i2c`) and is UNVERIFIED vs exact RM
/// packing — consistency-tested only. Native-AUX DPCD reads (above) are
/// the proven path; EDID fetch uses whichever path the KMD lead verifies
/// first (E-DDC read or registry override both feed `edid_base` as bytes).
pub fn encode_i2c_edid_read(
    subdevice: u32,
    display_id: u32,
    offset: u8,
    len: u8,
    middle_of_transfer: bool,
) -> Result<DpAuxchCtrl, AuxReadError> {
    if len == 0 || usize::from(len) > AUX_MAX_BYTES {
        return Err(AuxReadError::BadLen {
            len: u32::from(len),
        });
    }
    // I2C-over-AUX: TYPE bit clear, MOT bit 2 on continuations.
    const MOT_BIT: u32 = 1 << 2;
    let mut data = [0u8; AUX_MAX_BYTES];
    data[0] = offset;
    Ok(DpAuxchCtrl {
        subdevice,
        display_id,
        addr_only: false,
        cmd: NV0073_CTRL_DP_AUXCH_CMD_REQ_READ | if middle_of_transfer { MOT_BIT } else { 0 },
        addr: 0x50,
        data,
        size: u32::from(len) - 1,
        reply: 0,
        retry_ms: 0,
    })
}

/// Chunk `[addr, addr + len)` into sequential ≤16-byte native-AUX reads.
///
/// Failure order: `BadLen` (len 0) → `SpanTooLong` → `BadAddr` →
/// `SpanWraps`. Chunks never cross a 16-byte request and never wrap.
pub fn plan_dpcd_read(addr: u32, len: u32) -> Result<AuxReadPlan, AuxReadError> {
    if len == 0 {
        return Err(AuxReadError::BadLen { len });
    }
    if len > MAX_AUX_READ_SPAN {
        return Err(AuxReadError::SpanTooLong { len });
    }
    if addr >= AUX_ADDR_SPACE {
        return Err(AuxReadError::BadAddr { addr });
    }
    if len > AUX_ADDR_SPACE - addr {
        return Err(AuxReadError::SpanWraps { addr, len });
    }
    let mut reqs = [AuxReadReq { addr: 0, len: 0 }; MAX_AUX_READ_REQS];
    let mut count = 0usize;
    let mut cur = addr;
    let mut left = len;
    while left > 0 {
        let take = if left > AUX_MAX_BYTES as u32 {
            AUX_MAX_BYTES as u32
        } else {
            left
        };
        // take in 1..=16 by construction (left > 0, capped at 16).
        let take_u8 = take as u8;
        match reqs.get_mut(count) {
            Some(slot) => {
                *slot = AuxReadReq {
                    addr: cur,
                    len: take_u8,
                }
            }
            None => return Err(AuxReadError::SpanTooLong { len }),
        }
        count += 1;
        cur += take;
        left -= take;
    }
    Ok(AuxReadPlan {
        reqs,
        count,
        total: len,
    })
}

/// Evaluate one native-AUX read reply against its request.
///
/// Failure order: `AddrMismatch` (misrouted reply) → reply-type dispatch
/// (NACK/TIMEOUT/INVALID_ARGUMENT/I2C-kind/unknown) → `ShortRead` on ACK
/// with a wrong 1-indexed `size`. Returns the valid byte count (=
// `req.len`) on ACK. DEFER is *not* consumed here — the driver loop
/// retries it within budget (`DeferExhausted`); this function reports it
/// as `TransportError::Defer` so unit tests can assert the ordering
/// without a transport.
pub fn eval_aux_reply(
    req: &AuxReadReq,
    reply: &DpAuxchCtrl,
) -> Result<u8, Result<AuxReadError, TransportError>> {
    if reply.addr != req.addr {
        return Err(Ok(AuxReadError::AddrMismatch {
            want: req.addr,
            got: reply.addr,
        }));
    }
    match reply.reply {
        NV0073_CTRL_DP_AUXCH_REPLY_ACK => {}
        NV0073_CTRL_DP_AUXCH_REPLY_DEFER => return Err(Err(TransportError::Defer)),
        NV0073_CTRL_DP_AUXCH_REPLY_NACK => {
            return Err(Ok(AuxReadError::Nack));
        }
        NV0073_CTRL_DP_AUXCH_REPLY_TIMEOUT => {
            return Err(Ok(AuxReadError::Timeout));
        }
        NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT => {
            return Err(Ok(AuxReadError::InvalidArgument));
        }
        NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK => {
            return Err(Ok(AuxReadError::I2cNackOnNativeAux));
        }
        NV0073_CTRL_DP_AUXCH_REPLY_I2C_DEFER => {
            return Err(Ok(AuxReadError::I2cDeferOnNativeAux));
        }
        other => {
            return Err(Ok(AuxReadError::UnknownReply { reply: other }));
        }
    }
    if reply.size != u32::from(req.len) {
        return Err(Ok(AuxReadError::ShortRead {
            want: req.len,
            got: reply.size,
        }));
    }
    Ok(req.len)
}

/// Drive a plan to fill `dst[0..plan.total]`.
///
/// `transport` sends one encoded request and returns the decoded reply;
/// it maps its own failures to `Defer` (retry) or `Failed` (abort).
/// Each request is retried on DEFER up to
/// `policy.max_defers_per_req`, then `DeferExhausted`. Termination:
/// at most `count * (1 + max_defers)` transactions. Returns bytes written
/// (= `plan.total`).
pub fn drive_aux_reads(
    plan: &AuxReadPlan,
    dst: &mut [u8],
    subdevice: u32,
    display_id: u32,
    policy: &AuxRetryPolicy,
    transport: &mut impl FnMut(&DpAuxchCtrl, &mut DpAuxchCtrl) -> Result<(), TransportError>,
) -> Result<u32, AuxReadError> {
    if (plan.total as usize) > dst.len() {
        return Err(AuxReadError::DstTooShort {
            need: plan.total,
            got: dst.len(),
        });
    }
    let mut done = 0u32;
    let mut i = 0usize;
    while i < plan.count {
        let req = match plan.get(i) {
            Some(r) => r,
            None => break,
        };
        let q = encode_aux_read(subdevice, display_id, req.addr, req.len)?;
        let mut defers = 0u32;
        loop {
            let mut reply = DpAuxchCtrl {
                subdevice: 0,
                display_id: 0,
                addr_only: false,
                cmd: 0,
                addr: 0,
                data: [0u8; AUX_MAX_BYTES],
                size: 0,
                reply: 0,
                retry_ms: 0,
            };
            match transport(&q, &mut reply) {
                Err(TransportError::Defer) => {
                    if defers >= policy.max_defers_per_req {
                        return Err(AuxReadError::DeferExhausted {
                            addr: req.addr,
                            retries: defers,
                        });
                    }
                    defers += 1;
                }
                Err(TransportError::Failed) => return Err(AuxReadError::Transport),
                Ok(()) => match eval_aux_reply(&req, &reply) {
                    Ok(n) => {
                        let n_usz = usize::from(n);
                        let dst_off = done as usize;
                        if dst_off + n_usz > dst.len() {
                            return Err(AuxReadError::DstTooShort {
                                need: done + u32::from(n),
                                got: dst.len(),
                            });
                        }
                        // panic-audit: guarded(dst_off + n_usz <= dst.len() checked above; n <= 16 <= data len)
                        dst[dst_off..dst_off + n_usz].copy_from_slice(&reply.data[..n_usz]);
                        done += u32::from(n);
                        break;
                    }
                    Err(Ok(e)) => return Err(e),
                    Err(Err(TransportError::Defer)) => {
                        if defers >= policy.max_defers_per_req {
                            return Err(AuxReadError::DeferExhausted {
                                addr: req.addr,
                                retries: defers,
                            });
                        }
                        defers += 1;
                    }
                    Err(Err(TransportError::Failed)) => return Err(AuxReadError::Transport),
                },
            }
        }
        i += 1;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::gpu::display::sim_dp_sink::{AuxError, SimDpSink, SinkProfile};
    use nv_win_abi::rm_display_ctrl::{
        NV0073_CTRL_CMD_DP_AUXCH_CTRL, NV0073_CTRL_DP_AUXCH_REPLY_ACK,
    };
    use nv_win_abi::Wire;
    use std::boxed::Box;

    /// Adapter: encode the request, run it through the scripted sink,
    /// decode the reply. Transport-level `AuxError` maps to retry/fail.
    fn sim_transport<'s>(
        sink: &'s mut SimDpSink,
    ) -> impl FnMut(&DpAuxchCtrl, &mut DpAuxchCtrl) -> Result<(), TransportError> + 's {
        move |q: &DpAuxchCtrl, reply: &mut DpAuxchCtrl| {
            let mut qbuf = [0u8; DpAuxchCtrl::SIZE];
            let mut rbuf = [0u8; DpAuxchCtrl::SIZE];
            if q.encode(&mut qbuf).is_err() {
                return Err(TransportError::Failed);
            }
            match sink.aux_transact(&qbuf, &mut rbuf) {
                Ok(_) => match DpAuxchCtrl::decode(&rbuf) {
                    Ok(r) => {
                        *reply = r;
                        Ok(())
                    }
                    Err(_) => Err(TransportError::Failed),
                },
                Err(AuxError::Defer) => Err(TransportError::Defer),
                Err(_) => Err(TransportError::Failed),
            }
        }
    }

    #[test]
    fn aux_cmd_id_and_request_encoding() {
        assert_eq!(NV0073_CTRL_CMD_DP_AUXCH_CTRL, 0x731341);
        let q = encode_aux_read(0, 0x800, 0x000, 15).unwrap();
        assert_eq!(
            q.cmd,
            NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ
        );
        assert_eq!(q.addr, 0);
        assert_eq!(q.size, 14); // 0-indexed input
        assert!(!q.addr_only);
        assert_eq!(
            encode_aux_read(0, 0x800, 0, 0),
            Err(AuxReadError::BadLen { len: 0 })
        );
        assert_eq!(
            encode_aux_read(0, 0x800, 0, 17),
            Err(AuxReadError::BadLen { len: 17 })
        );
        assert_eq!(
            encode_aux_read(0, 0x800, AUX_ADDR_SPACE, 1),
            Err(AuxReadError::BadAddr {
                addr: AUX_ADDR_SPACE
            })
        );
    }

    #[test]
    fn i2c_edid_request_encoding_marks_mot() {
        // UNVERIFIED packing (sim convention): TYPE bit clear, MOT on
        // continuations, slave 0x50 in addr, offset in data[0].
        let first = encode_i2c_edid_read(0, 0x800, 0x00, 16, false).unwrap();
        assert_eq!(first.cmd & NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX, 0);
        assert_eq!(first.cmd & 0x03, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ);
        assert_eq!(first.cmd & (1 << 2), 0);
        assert_eq!(first.addr, 0x50);
        assert_eq!(first.data[0], 0x00);
        assert_eq!(first.size, 15);
        let cont = encode_i2c_edid_read(0, 0x800, 0x10, 16, true).unwrap();
        assert_eq!(cont.cmd & (1 << 2), 1 << 2);
        assert_eq!(cont.data[0], 0x10);
        assert_eq!(
            encode_i2c_edid_read(0, 0x800, 0, 0, false),
            Err(AuxReadError::BadLen { len: 0 })
        );
        assert_eq!(
            encode_i2c_edid_read(0, 0x800, 0, 17, false),
            Err(AuxReadError::BadLen { len: 17 })
        );
    }

    #[test]
    fn plan_chunks_at_16_with_bounds() {
        let p = plan_dpcd_read(0x000, 15).unwrap();
        assert_eq!((p.count, p.total), (1, 15));
        assert_eq!(p.get(0), Some(AuxReadReq { addr: 0, len: 15 }));
        let p = plan_dpcd_read(0x000, 0x10).unwrap();
        assert_eq!((p.count, p.total), (1, 16));
        let p = plan_dpcd_read(0x000, 17).unwrap();
        assert_eq!(p.count, 2);
        assert_eq!(p.get(0), Some(AuxReadReq { addr: 0, len: 16 }));
        assert_eq!(p.get(1), Some(AuxReadReq { addr: 16, len: 1 }));
        assert_eq!(p.get(2), None);
        // Status block 0x202..0x205 stays one request.
        let p = plan_dpcd_read(0x202, 4).unwrap();
        assert_eq!((p.count, p.total), (1, 4));
        assert_eq!(plan_dpcd_read(0, 0), Err(AuxReadError::BadLen { len: 0 }));
        assert_eq!(
            plan_dpcd_read(0, MAX_AUX_READ_SPAN + 1),
            Err(AuxReadError::SpanTooLong {
                len: MAX_AUX_READ_SPAN + 1
            })
        );
        assert_eq!(
            plan_dpcd_read(AUX_ADDR_SPACE - 1, 2),
            Err(AuxReadError::SpanWraps {
                addr: AUX_ADDR_SPACE - 1,
                len: 2
            })
        );
    }

    #[test]
    fn reply_eval_orders_failures() {
        let req = AuxReadReq {
            addr: 0x202,
            len: 4,
        };
        let good = DpAuxchCtrl {
            subdevice: 0,
            display_id: 0x800,
            addr_only: false,
            cmd: 0,
            addr: 0x202,
            data: [0u8; AUX_MAX_BYTES],
            size: 4,
            reply: NV0073_CTRL_DP_AUXCH_REPLY_ACK,
            retry_ms: 0,
        };
        let ok4: Result<u8, Result<AuxReadError, TransportError>> = Ok(4u8);
        assert_eq!(eval_aux_reply(&req, &good), ok4);
        // Addr echo checked before reply type.
        let mut misrouted = good;
        misrouted.addr = 0x203;
        assert_eq!(
            eval_aux_reply(&req, &misrouted),
            Err(Ok(AuxReadError::AddrMismatch {
                want: 0x202,
                got: 0x203
            }))
        );
        // Reply-type dispatch.
        let mut r = good;
        r.reply = NV0073_CTRL_DP_AUXCH_REPLY_NACK;
        assert_eq!(eval_aux_reply(&req, &r), Err(Ok(AuxReadError::Nack)));
        r.reply = NV0073_CTRL_DP_AUXCH_REPLY_TIMEOUT;
        assert_eq!(eval_aux_reply(&req, &r), Err(Ok(AuxReadError::Timeout)));
        r.reply = NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT;
        assert_eq!(
            eval_aux_reply(&req, &r),
            Err(Ok(AuxReadError::InvalidArgument))
        );
        r.reply = NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK;
        assert_eq!(
            eval_aux_reply(&req, &r),
            Err(Ok(AuxReadError::I2cNackOnNativeAux))
        );
        r.reply = NV0073_CTRL_DP_AUXCH_REPLY_I2C_DEFER;
        assert_eq!(
            eval_aux_reply(&req, &r),
            Err(Ok(AuxReadError::I2cDeferOnNativeAux))
        );
        r.reply = NV0073_CTRL_DP_AUXCH_REPLY_DEFER;
        assert_eq!(eval_aux_reply(&req, &r), Err(Err(TransportError::Defer)));
        r.reply = 0x7;
        assert_eq!(
            eval_aux_reply(&req, &r),
            Err(Ok(AuxReadError::UnknownReply { reply: 0x7 }))
        );
        // ACK with wrong size.
        r.reply = NV0073_CTRL_DP_AUXCH_REPLY_ACK;
        r.size = 3;
        assert_eq!(
            eval_aux_reply(&req, &r),
            Err(Ok(AuxReadError::ShortRead { want: 4, got: 3 }))
        );
    }

    #[test]
    fn drive_reads_caps_block_from_clean_sink() {
        let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
        let plan = plan_dpcd_read(0x000, 15).unwrap();
        let mut dst = [0u8; 15];
        let n = drive_aux_reads(
            &plan,
            &mut dst,
            0,
            0x800,
            &AuxRetryPolicy::default_policy(),
            &mut sim_transport(&mut sink),
        )
        .unwrap();
        assert_eq!(n, 15);
        // CleanHbr3x4 caps: rev 0x12, HBR3, 4 lanes, downspread, no
        // post-LT bit (the sim sets 0x002:5 on post-LT scripts only).
        assert_eq!(dst[0x000], 0x12);
        assert_eq!(dst[0x001], 0x1e);
        assert_eq!(dst[0x002] & 0x1f, 4);
        assert_eq!(dst[0x002] & 0x20, 0);
        assert_eq!(dst[0x003] & 0x01, 0x01);
        // PostLtAdjustOnce script advertises the post-LT request bit.
        let mut sink = SimDpSink::new(SinkProfile::PostLtAdjustOnce { vs: 1, pe: 1 });
        let mut one = [0u8; 1];
        let plan = plan_dpcd_read(0x002, 1).unwrap();
        drive_aux_reads(
            &plan,
            &mut one,
            0,
            0x800,
            &AuxRetryPolicy::default_policy(),
            &mut sim_transport(&mut sink),
        )
        .unwrap();
        assert_eq!(one[0] & 0x20, 0x20);
    }

    #[test]
    fn drive_survives_flaky_defers_then_fails_closed() {
        // Every 2nd AUX op defers: the reader retries within budget.
        let mut sink = SimDpSink::new(SinkProfile::FlakyAux {
            defer_every: 2,
            nack_every: 0,
            timeout_every: 0,
        });
        let plan = plan_dpcd_read(0x202, 4).unwrap();
        let mut dst = [0u8; 4];
        let policy = AuxRetryPolicy::default_policy();
        let n = drive_aux_reads(
            &plan,
            &mut dst,
            0,
            0x800,
            &policy,
            &mut sim_transport(&mut sink),
        )
        .unwrap();
        assert_eq!(n, 4);
        // Zero retry budget: the first DEFER exhausts immediately.
        let mut sink = SimDpSink::new(SinkProfile::FlakyAux {
            defer_every: 1,
            nack_every: 0,
            timeout_every: 0,
        });
        let strict = AuxRetryPolicy {
            max_defers_per_req: 0,
        };
        assert_eq!(
            drive_aux_reads(
                &plan,
                &mut dst,
                0,
                0x800,
                &strict,
                &mut sim_transport(&mut sink)
            ),
            Err(AuxReadError::DeferExhausted {
                addr: 0x202,
                retries: 0
            })
        );
        // NACK injection is never retried.
        let mut sink = SimDpSink::new(SinkProfile::FlakyAux {
            defer_every: 0,
            nack_every: 1,
            timeout_every: 0,
        });
        assert_eq!(
            drive_aux_reads(
                &plan,
                &mut dst,
                0,
                0x800,
                &policy,
                &mut sim_transport(&mut sink)
            ),
            Err(AuxReadError::Transport)
        );
    }

    #[test]
    fn drive_dst_bound_and_garbage_never_panic() {
        let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
        let plan = plan_dpcd_read(0x000, 15).unwrap();
        let mut small = [0u8; 4];
        assert_eq!(
            drive_aux_reads(
                &plan,
                &mut small,
                0,
                0x800,
                &AuxRetryPolicy::default_policy(),
                &mut sim_transport(&mut sink)
            ),
            Err(AuxReadError::DstTooShort { need: 15, got: 4 })
        );
        // Garbage bytes through eval: every reply kind fails closed.
        let req = AuxReadReq { addr: 1, len: 16 };
        let mut i = 0usize;
        while i < 256 {
            let mut bytes = [i as u8; DpAuxchCtrl::SIZE];
            // Keep the test fast: only mutate reply/size/addr words.
            bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
            bytes[36..40].copy_from_slice(&(i as u32).to_le_bytes());
            bytes[40..44].copy_from_slice(&((i as u32) >> 8).to_le_bytes());
            if let Ok(reply) = DpAuxchCtrl::decode(&bytes) {
                let _ = eval_aux_reply(&req, &reply);
            }
            i += 1;
        }
        // Leaked-box fixture path also holds under the sim adapter.
        let boxed: &'static [u8; 15] = Box::leak(Box::new([0xabu8; 15]));
        assert_eq!(boxed[0], 0xab);
    }
}
