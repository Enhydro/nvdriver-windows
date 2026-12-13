//! Transport contract tests for the RmLink skeleton against a
//! scripted fake GSP channel (roadmap §11.7 Item 4). Evidence
//! `[V]` offline only: no real GSP RPC, no hardware. The fake
//! GSP ledgers every frame and replies per script; assertions
//! pin the wire format, status passthrough, fail-closed alloc
//! default, per-step epoch re-read, and journal-before-issue.

use nv_win_core::gpu::display::rm_link_transport::{
    encode_frame, issue_control, DenyRmLink, EpochSource, GspRpcChannel, JournalSink, RmLink,
    RmLinkError, RmTransport, MAX_RM_PARAMS,
};

/// Scripted fake GSP: records frames, replies from a per-cmd
/// table, optional blanket status failure.
struct FakeGsp {
    frames: Vec<Vec<u8>>,
    replies: Vec<(u32, Vec<u8>)>,
    fail_status: Option<u32>,
}

impl FakeGsp {
    fn new() -> Self {
        Self {
            frames: Vec::new(),
            replies: Vec::new(),
            fail_status: None,
        }
    }
    fn on(mut self, cmd: u32, reply: Vec<u8>) -> Self {
        self.replies.push((cmd, reply));
        self
    }
}

impl GspRpcChannel for FakeGsp {
    fn call(&mut self, frame: &[u8], reply: &mut [u8]) -> Result<usize, u32> {
        self.frames.push(frame.to_vec());
        if let Some(s) = self.fail_status {
            return Err(s);
        }
        let cmd = if frame.len() >= 4 {
            u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]])
        } else {
            0
        };
        let src: &[u8] = self
            .replies
            .iter()
            .find(|(c, _)| *c == cmd)
            .map(|(_, r)| r.as_slice())
            .unwrap_or(&[]);
        let n = src.len().min(reply.len());
        if let Some(dst) = reply.get_mut(..n) {
            dst.copy_from_slice(&src[..n]);
        }
        Ok(n)
    }
}

struct SeqEpoch {
    seq: Vec<bool>,
    pos: usize,
}

impl EpochSource for SeqEpoch {
    fn epoch_valid(&mut self) -> bool {
        let v = self.seq.get(self.pos).copied().unwrap_or(false);
        self.pos += 1;
        v
    }
}

struct OkJournal {
    intents: Vec<(u16, u32)>,
}

impl JournalSink for OkJournal {
    fn record_intent(&mut self, step_id: u16, cmd: u32) -> Result<(), RmLinkError> {
        self.intents.push((step_id, cmd));
        Ok(())
    }
}

#[test]
fn contract_frame_reply_and_status_passthrough() {
    // ASSIGN_SOR-shaped exchange: 80 B params in, 80 B reply out.
    let params = vec![0xABu8; 80];
    let mut want = vec![0u8; 86];
    assert_eq!(encode_frame(0x731152, &params, &mut want), Ok(86));
    let reply80 = vec![0xCDu8; 80];
    let mut link = RmLink::new(FakeGsp::new().on(0x731152, reply80.clone()));
    let mut reply = [0u8; 80];
    let n = link.control(0x731152, &params, &mut reply).unwrap();
    assert_eq!(n, 80);
    assert_eq!(&reply[..], &reply80[..]);
    assert_eq!(link.channel_mut().frames, vec![want]);
    // Unscripted cmd replies empty with Ok(0): caller distinguishes
    // by expected length, transport never invents bytes.
    let mut small = [0u8; 4];
    assert_eq!(link.control(0x999999, &[1], &mut small), Ok(0));
    // Status passthrough is verbatim.
    link.channel_mut().fail_status = Some(0x1f);
    assert_eq!(
        link.control(0x731152, &params, &mut small),
        Err(RmLinkError::Transport(0x1f))
    );
}

#[test]
fn contract_alloc_default_and_deny_stub_issue_nothing() {
    let mut link = RmLink::new(FakeGsp::new());
    assert_eq!(
        link.alloc_object(0x90f1, &[1, 2, 3]),
        Err(RmLinkError::AllocUnsupported)
    );
    assert!(link.channel_mut().frames.is_empty());
    let mut deny = DenyRmLink;
    assert_eq!(
        deny.alloc_object(0x90f1, &[]),
        Err(RmLinkError::AllocUnsupported)
    );
    assert_eq!(
        deny.control(0x731152, &[1], &mut [0u8; 8]),
        Err(RmLinkError::Denied)
    );
}

#[test]
fn contract_epoch_reread_per_step_and_journal_before_issue() {
    // Epoch flips stale mid-sequence: step 1 issues, step 2 aborts
    // before journal/transport.
    let mut link = RmLink::new(FakeGsp::new().on(0x731152, vec![1, 2, 3, 4]));
    let mut epoch = SeqEpoch {
        seq: vec![true, false],
        pos: 0,
    };
    let mut journal = OkJournal {
        intents: Vec::new(),
    };
    let mut reply = [0u8; 8];
    let n = issue_control(
        &mut link,
        &mut epoch,
        &mut journal,
        1,
        0x731152,
        &[9],
        &mut reply,
    )
    .unwrap();
    assert_eq!(n, 4);
    assert_eq!(
        issue_control(
            &mut link,
            &mut epoch,
            &mut journal,
            2,
            0x731152,
            &[9],
            &mut reply
        ),
        Err(RmLinkError::EpochDenied)
    );
    assert_eq!(journal.intents, vec![(1, 0x731152)]);
    assert_eq!(link.channel_mut().frames.len(), 1);
    assert_eq!(epoch.pos, 2);
}

#[test]
fn contract_oversize_params_never_reach_channel() {
    let mut link = RmLink::new(FakeGsp::new());
    let big = vec![0u8; MAX_RM_PARAMS + 1];
    assert_eq!(
        link.control(0x731152, &big, &mut [0u8; 8]),
        Err(RmLinkError::ParamsTooLarge {
            len: MAX_RM_PARAMS + 1
        })
    );
    assert!(link.channel_mut().frames.is_empty());
}
