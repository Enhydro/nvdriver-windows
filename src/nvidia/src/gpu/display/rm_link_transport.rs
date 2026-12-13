//! Pure `#![no_std]` RmLink kernel-transport skeleton (roadmap
//! §11.7 Item 4, stack-only): the byte-level RM transport contract
//! the kernel seat will drive over a real GSP RPC channel.
//!
//! Shape provenance: the `RmTransport` trait delta (typed `control`
//! plus a fail-closed default `alloc_object`) was agreed with the
//! KMD lead for the gate-5a executor seams; this module lifts that
//! delta into a self-contained core skeleton on current main so
//! the kernel seat can implement the channel seam without touching
//! core logic. The modeset-transition `RmLink` trait in
//! `modeset_transition_executor` is a different, step-level
//! surface and is intentionally not reused here.
//!
//! Discipline (deny-by-default, fail-closed):
//! - `alloc_object` defaults to a typed `AllocUnsupported` error;
//!   neither `RmLink` nor `DenyRmLink` overrides it, so no object
//!   allocation can succeed until an approved stage adds an
//!   explicit override in the kernel seat.
//! - `EpochSource` is re-read before every issued control via
//!   `issue_control`; a stale epoch aborts before any transport
//!   call.
//! - Journal intent is recorded BEFORE the transport call; a
//!   journal failure aborts fail-closed and nothing is issued.
//!
//! Evidence: `[A]` design (this file + roadmap §11.7 Item 4),
//! `[V]` offline contract/unit/fuzz tests. No real GSP RPC lives
//! here: `GspRpcChannel` is the seam the kernel seat implements
//! later over its GSP transport. Nothing in this module is called
//! from the kernel today.

/// Frame header: RM control id (`u32` LE) + params length (`u16` LE).
pub const RM_FRAME_HEADER_BYTES: usize = 6;
/// Largest params blob `RmLink::control` accepts. Gate-5a RM
/// params in-tree are ≤84 B; 512 B leaves headroom while keeping
/// the frame buffer (and any stack placement) well under the
/// 1024 B kernel frame limit. Kernel seats must still place
/// `RmLink` in device/adapter storage, not on a hot stack.
pub const MAX_RM_PARAMS: usize = 512;
/// Largest encoded frame: header + params.
pub const MAX_RM_FRAME: usize = RM_FRAME_HEADER_BYTES + MAX_RM_PARAMS;

/// Typed transport failures. `Transport` carries the RM/GSP
/// status code verbatim for caller-side classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RmLinkError {
    /// Deny-stub transport: no call was issued.
    Denied,
    /// `alloc_object` has no override at this stage (fail-closed
    /// default); no allocation was attempted.
    AllocUnsupported,
    /// Params exceed `MAX_RM_PARAMS`; nothing was encoded/issued.
    ParamsTooLarge { len: usize },
    /// Destination buffer too small for the frame/reply.
    BufferTooSmall { needed: usize, have: usize },
    /// Channel returned this RM/GSP status code.
    Transport(u32),
    /// Journal intent could not be recorded; nothing was issued.
    JournalFailed,
    /// Live epoch re-read denied; nothing was issued.
    EpochDenied,
}

/// Byte-level GSP RPC seam. The kernel seat implements this over
/// its real GSP transport later; offline tests implement it with
/// a scripted fake. `frame` is one encoded RM control frame
/// (see `encode_frame`); implementations fill `reply` and return
/// its length (must be ≤ `reply.len()`), or an RM/GSP status.
pub trait GspRpcChannel {
    fn call(&mut self, frame: &[u8], reply: &mut [u8]) -> Result<usize, u32>;
}

/// Byte-level RM transport contract (agreed trait delta).
/// `alloc_object` defaults fail-closed: an implementation that
/// cannot allocate at the current stage simply does not override
/// it, and allocation attempts surface `AllocUnsupported`.
pub trait RmTransport {
    fn control(&mut self, cmd: u32, params: &[u8], reply: &mut [u8]) -> Result<usize, RmLinkError>;
    fn alloc_object(&mut self, _class: u32, _params: &[u8]) -> Result<u32, RmLinkError> {
        Err(RmLinkError::AllocUnsupported)
    }
}

/// Encode one RM control frame into `out`, returning its length.
/// Exact-fit semantics: `out.len()` must be at least
/// `6 + params.len()`; on `BufferTooSmall`/`ParamsTooLarge`
/// nothing is written (length checks precede any store).
pub fn encode_frame(cmd: u32, params: &[u8], out: &mut [u8]) -> Result<usize, RmLinkError> {
    if params.len() > MAX_RM_PARAMS {
        return Err(RmLinkError::ParamsTooLarge { len: params.len() });
    }
    let needed = RM_FRAME_HEADER_BYTES + params.len();
    if out.len() < needed {
        return Err(RmLinkError::BufferTooSmall {
            needed,
            have: out.len(),
        });
    }
    // Length checks above prove out.len() >= needed, so the zip
    // below writes exactly `needed` bytes with no indexing.
    let header = cmd
        .to_le_bytes()
        .into_iter()
        .chain((params.len() as u16).to_le_bytes());
    for (dst, src) in out.iter_mut().zip(header.chain(params.iter().copied())) {
        *dst = src;
    }
    Ok(needed)
}

/// Concrete transport over a `GspRpcChannel`. Deliberately does
/// NOT override `alloc_object`: the fail-closed trait default
/// applies until an approved stage adds allocation in the
/// kernel seat.
pub struct RmLink<C: GspRpcChannel> {
    channel: C,
    frame: [u8; MAX_RM_FRAME],
}

impl<C: GspRpcChannel> RmLink<C> {
    pub fn new(channel: C) -> Self {
        Self {
            channel,
            frame: [0u8; MAX_RM_FRAME],
        }
    }
    pub fn channel_mut(&mut self) -> &mut C {
        &mut self.channel
    }
}

impl<C: GspRpcChannel> RmTransport for RmLink<C> {
    fn control(&mut self, cmd: u32, params: &[u8], reply: &mut [u8]) -> Result<usize, RmLinkError> {
        let n = encode_frame(cmd, params, &mut self.frame)?;
        // n is encode_frame's proven length (<= frame size), so
        // the get always succeeds; the empty fallback is defensive.
        let frame = match self.frame.get(..n) {
            Some(f) => f,
            None => &[],
        };
        let got = self
            .channel
            .call(frame, reply)
            .map_err(RmLinkError::Transport)?;
        if got > reply.len() {
            // Channel violated its contract; never report a
            // length the caller buffer cannot hold.
            return Err(RmLinkError::BufferTooSmall {
                needed: got,
                have: reply.len(),
            });
        }
        Ok(got)
    }
}

/// Deny-stub transport: every control is refused without any
/// channel involvement, and `alloc_object` inherits the
/// fail-closed default (no override here by design).
pub struct DenyRmLink;

impl RmTransport for DenyRmLink {
    fn control(
        &mut self,
        _cmd: u32,
        _params: &[u8],
        _reply: &mut [u8],
    ) -> Result<usize, RmLinkError> {
        Err(RmLinkError::Denied)
    }
}

/// Live permit-epoch source, re-read before every issued step
/// (the KMD seat re-reads persisted state; offline fakes flip
/// it mid-plan). `false` aborts fail-closed before any issue.
pub trait EpochSource {
    fn epoch_valid(&mut self) -> bool;
}

/// Re-read the epoch source once; `EpochDenied` when stale.
pub fn require_epoch<E: EpochSource>(src: &mut E) -> Result<(), RmLinkError> {
    if src.epoch_valid() {
        Ok(())
    } else {
        Err(RmLinkError::EpochDenied)
    }
}

/// Write-ahead journal sink: intent for a step must be durable
/// before the transport issues it.
pub trait JournalSink {
    fn record_intent(&mut self, step_id: u16, cmd: u32) -> Result<(), RmLinkError>;
}

/// Fail-closed issue path, in order: live epoch re-read ->
/// journal intent -> transport control. Any earlier failure
/// aborts with a typed error and issues nothing.
pub fn issue_control<T: RmTransport, E: EpochSource, J: JournalSink>(
    t: &mut T,
    epoch: &mut E,
    journal: &mut J,
    step_id: u16,
    cmd: u32,
    params: &[u8],
    reply: &mut [u8],
) -> Result<usize, RmLinkError> {
    require_epoch(epoch)?;
    journal.record_intent(step_id, cmd)?;
    t.control(cmd, params, reply)
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    /// Scripted channel: ledgers every frame, replies per script.
    struct ScriptChannel {
        calls: Vec<Vec<u8>>,
        reply: Vec<u8>,
        status: Option<u32>,
        lie_len: Option<usize>,
    }

    impl ScriptChannel {
        fn new(reply: Vec<u8>) -> Self {
            Self {
                calls: Vec::new(),
                reply,
                status: None,
                lie_len: None,
            }
        }
    }

    impl GspRpcChannel for ScriptChannel {
        fn call(&mut self, frame: &[u8], reply: &mut [u8]) -> Result<usize, u32> {
            self.calls.push(frame.to_vec());
            if let Some(s) = self.status {
                return Err(s);
            }
            if let Some(n) = self.lie_len {
                return Ok(n);
            }
            let n = self.reply.len().min(reply.len());
            if let Some(dst) = reply.get_mut(..n) {
                dst.copy_from_slice(&self.reply[..n]);
            }
            Ok(n)
        }
    }

    struct FlipEpoch {
        valid: bool,
        calls: u32,
    }

    impl EpochSource for FlipEpoch {
        fn epoch_valid(&mut self) -> bool {
            self.calls += 1;
            self.valid
        }
    }

    struct RecordingJournal {
        intents: Vec<(u16, u32)>,
        fail: bool,
    }

    impl JournalSink for RecordingJournal {
        fn record_intent(&mut self, step_id: u16, cmd: u32) -> Result<(), RmLinkError> {
            if self.fail {
                return Err(RmLinkError::JournalFailed);
            }
            self.intents.push((step_id, cmd));
            Ok(())
        }
    }

    #[test]
    fn frame_golden_bytes_and_exact_fit() {
        let mut out = [0u8; 16];
        let n = encode_frame(0x731152, &[1, 2, 3], &mut out).unwrap();
        assert_eq!(n, 9);
        assert_eq!(&out[..9], &[0x52, 0x11, 0x73, 0x00, 0x03, 0x00, 1, 2, 3]);
        // Exact fit at 9 B is Ok; 8 B is typed BufferTooSmall.
        let mut exact = [0u8; 9];
        assert_eq!(encode_frame(0x731152, &[1, 2, 3], &mut exact), Ok(9));
        let mut short = [0u8; 8];
        assert_eq!(
            encode_frame(0x731152, &[1, 2, 3], &mut short),
            Err(RmLinkError::BufferTooSmall { needed: 9, have: 8 })
        );
        // Oversize params rejected before encoding regardless of out.
        let big = [0u8; MAX_RM_PARAMS + 1];
        assert_eq!(
            encode_frame(0, &big, &mut out),
            Err(RmLinkError::ParamsTooLarge {
                len: MAX_RM_PARAMS + 1
            })
        );
    }

    #[test]
    fn rmlink_control_passes_frame_and_reply() {
        let mut link = RmLink::new(ScriptChannel::new(vec![0xAA, 0xBB]));
        let mut reply = [0u8; 8];
        let n = link.control(0x731343, &[9, 8], &mut reply).unwrap();
        assert_eq!(n, 2);
        assert_eq!(&reply[..2], &[0xAA, 0xBB]);
        assert_eq!(link.channel_mut().calls.len(), 1);
        assert_eq!(
            link.channel_mut().calls[0],
            vec![0x43, 0x13, 0x73, 0x00, 0x02, 0x00, 9, 8]
        );
        // Channel status passes through typed.
        link.channel_mut().status = Some(0x1f);
        assert_eq!(
            link.control(0x731343, &[9], &mut reply),
            Err(RmLinkError::Transport(0x1f))
        );
        // Channel lying about length > reply buffer is refused.
        link.channel_mut().status = None;
        link.channel_mut().lie_len = Some(99);
        assert_eq!(
            link.control(0x731343, &[9], &mut reply),
            Err(RmLinkError::BufferTooSmall {
                needed: 99,
                have: 8
            })
        );
    }

    #[test]
    fn alloc_object_default_is_fail_closed_everywhere() {
        let mut link = RmLink::new(ScriptChannel::new(Vec::new()));
        assert_eq!(
            link.alloc_object(0x67, &[]),
            Err(RmLinkError::AllocUnsupported)
        );
        // Default must not touch the channel either.
        assert!(link.channel_mut().calls.is_empty());
        let mut deny = DenyRmLink;
        assert_eq!(
            deny.alloc_object(0x67, &[]),
            Err(RmLinkError::AllocUnsupported)
        );
        assert_eq!(
            deny.control(0x731152, &[1], &mut [0u8; 4]),
            Err(RmLinkError::Denied)
        );
    }

    #[test]
    fn require_epoch_direct_semantics() {
        let mut ok = FlipEpoch {
            valid: true,
            calls: 0,
        };
        assert_eq!(require_epoch(&mut ok), Ok(()));
        assert_eq!(ok.calls, 1);
        let mut stale = FlipEpoch {
            valid: false,
            calls: 0,
        };
        assert_eq!(require_epoch(&mut stale), Err(RmLinkError::EpochDenied));
        assert_eq!(stale.calls, 1);
    }

    #[test]
    fn issue_control_epoch_journal_order_fail_closed() {
        // Happy path: epoch re-read, journal intent, then issue.
        let mut link = RmLink::new(ScriptChannel::new(vec![7]));
        let mut epoch = FlipEpoch {
            valid: true,
            calls: 0,
        };
        let mut journal = RecordingJournal {
            intents: Vec::new(),
            fail: false,
        };
        let mut reply = [0u8; 4];
        let n = issue_control(
            &mut link,
            &mut epoch,
            &mut journal,
            3,
            0x731152,
            &[1],
            &mut reply,
        )
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(epoch.calls, 1);
        assert_eq!(journal.intents, vec![(3, 0x731152)]);
        assert_eq!(link.channel_mut().calls.len(), 1);
        // Stale epoch: nothing journaled, nothing issued.
        let mut epoch2 = FlipEpoch {
            valid: false,
            calls: 0,
        };
        let mut journal2 = RecordingJournal {
            intents: Vec::new(),
            fail: false,
        };
        assert_eq!(
            issue_control(
                &mut link,
                &mut epoch2,
                &mut journal2,
                4,
                0x731152,
                &[1],
                &mut reply
            ),
            Err(RmLinkError::EpochDenied)
        );
        assert!(journal2.intents.is_empty());
        assert_eq!(link.channel_mut().calls.len(), 1);
        // Journal failure: epoch was re-read, transport untouched.
        let mut epoch3 = FlipEpoch {
            valid: true,
            calls: 0,
        };
        let mut journal3 = RecordingJournal {
            intents: Vec::new(),
            fail: true,
        };
        assert_eq!(
            issue_control(
                &mut link,
                &mut epoch3,
                &mut journal3,
                5,
                0x731152,
                &[1],
                &mut reply
            ),
            Err(RmLinkError::JournalFailed)
        );
        assert_eq!(epoch3.calls, 1);
        assert_eq!(link.channel_mut().calls.len(), 1);
    }
}
