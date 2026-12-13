//! Deterministic seeded property sweeps for `rm_link_transport`
//! (roadmap §11.7 Item 4). Evidence `[V]` offline only. Malformed
//! frames, lying channels, stale epochs and failing journals must
//! fail closed with typed errors — never panic, never issue.

use nv_win_core::gpu::display::rm_link_transport::{
    encode_frame, issue_control, DenyRmLink, EpochSource, GspRpcChannel, JournalSink, RmLink,
    RmLinkError, RmTransport, MAX_RM_PARAMS,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }
    fn boolv(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

/// Echo channel: replies with the params payload, ledgers calls.
struct EchoChannel {
    calls: u32,
    lie: Option<usize>,
    status: Option<u32>,
}

impl GspRpcChannel for EchoChannel {
    fn call(&mut self, frame: &[u8], reply: &mut [u8]) -> Result<usize, u32> {
        self.calls += 1;
        if let Some(s) = self.status {
            return Err(s);
        }
        if let Some(n) = self.lie {
            return Ok(n);
        }
        let payload = if frame.len() >= 6 { &frame[6..] } else { &[] };
        let n = payload.len().min(reply.len());
        if let Some(dst) = reply.get_mut(..n) {
            dst.copy_from_slice(&payload[..n]);
        }
        Ok(n)
    }
}

struct ConstEpoch(bool);
impl EpochSource for ConstEpoch {
    fn epoch_valid(&mut self) -> bool {
        self.0
    }
}

struct SwitchJournal(bool);
impl JournalSink for SwitchJournal {
    fn record_intent(&mut self, _step_id: u16, _cmd: u32) -> Result<(), RmLinkError> {
        if self.0 {
            Ok(())
        } else {
            Err(RmLinkError::JournalFailed)
        }
    }
}

#[test]
fn fuzz_encode_frame_roundtrip_and_bounds() {
    let mut r = XorShift::new(0x11f1);
    let mut out = vec![0u8; MAX_RM_PARAMS + 64];
    for _ in 0..2048 {
        let cmd = r.u32v();
        let plen = r.below(MAX_RM_PARAMS + 64);
        let mut params = vec![0u8; plen];
        for b in &mut params {
            *b = r.byte();
        }
        let res = encode_frame(cmd, &params, &mut out);
        if plen > MAX_RM_PARAMS {
            assert_eq!(res, Err(RmLinkError::ParamsTooLarge { len: plen }));
        } else {
            let n = res.unwrap();
            assert_eq!(n, 6 + plen);
            assert_eq!(&out[0..4], &cmd.to_le_bytes());
            assert_eq!(&out[4..6], &(plen as u16).to_le_bytes());
            assert_eq!(&out[6..n], &params[..]);
        }
        // Random small destination: never panics, exact-fit only.
        let dlen = r.below(24);
        let mut small = vec![0u8; dlen];
        let short_params = &params[..plen.min(8)];
        let res2 = encode_frame(cmd, short_params, &mut small);
        if dlen >= 6 + short_params.len() && short_params.len() <= MAX_RM_PARAMS {
            assert!(res2.is_ok());
        } else {
            assert!(res2.is_err());
        }
    }
}

#[test]
fn fuzz_control_lying_channel_and_status_fail_closed() {
    let mut r = XorShift::new(0x22e2);
    for _ in 0..1024 {
        let lie = r.below(600);
        let status = if r.boolv() { Some(r.u32v()) } else { None };
        let mut link = RmLink::new(EchoChannel {
            calls: 0,
            lie: Some(lie),
            status,
        });
        let mut reply = [0u8; 32];
        let res = link.control(r.u32v(), &[1, 2, 3], &mut reply);
        if let Some(s) = status {
            assert_eq!(res, Err(RmLinkError::Transport(s)));
        } else if lie > reply.len() {
            assert_eq!(
                res,
                Err(RmLinkError::BufferTooSmall {
                    needed: lie,
                    have: 32
                })
            );
        } else {
            assert_eq!(res, Ok(lie));
        }
        assert_eq!(link.channel_mut().calls, 1);
    }
}

#[test]
fn fuzz_issue_control_epoch_journal_oracle() {
    let mut r = XorShift::new(0x33d3);
    for _ in 0..1024 {
        let epoch_ok = r.boolv();
        let journal_ok = r.boolv();
        let mut link = RmLink::new(EchoChannel {
            calls: 0,
            lie: None,
            status: None,
        });
        let mut epoch = ConstEpoch(epoch_ok);
        let mut journal = SwitchJournal(journal_ok);
        let mut reply = [0u8; 16];
        let res = issue_control(
            &mut link,
            &mut epoch,
            &mut journal,
            7,
            0x731152,
            &[5, 6],
            &mut reply,
        );
        if !epoch_ok {
            assert_eq!(res, Err(RmLinkError::EpochDenied));
            assert_eq!(link.channel_mut().calls, 0);
        } else if !journal_ok {
            assert_eq!(res, Err(RmLinkError::JournalFailed));
            assert_eq!(link.channel_mut().calls, 0);
        } else {
            assert_eq!(res, Ok(2));
            assert_eq!(&reply[..2], &[5, 6]);
            assert_eq!(link.channel_mut().calls, 1);
        }
    }
}

#[test]
fn fuzz_deny_stub_never_issues() {
    let mut r = XorShift::new(0x44c4);
    let mut deny = DenyRmLink;
    for _ in 0..256 {
        let cmd = r.u32v();
        let plen = r.below(64);
        let params = vec![0u8; plen];
        assert_eq!(
            deny.control(cmd, &params, &mut [0u8; 16]),
            Err(RmLinkError::Denied)
        );
        assert_eq!(
            deny.alloc_object(cmd, &params),
            Err(RmLinkError::AllocUnsupported)
        );
    }
}
