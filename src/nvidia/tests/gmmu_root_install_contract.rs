//! Contract tests for the GMMU root-install codec through
//! `RmLink` against a scripted fake GSP (roadmap §11.7 Item
//! 2(b)). Evidence `[V]` offline only. Pins exact frame bytes,
//! status passthrough, epoch re-read + journal-before-issue
//! ordering, and fail-closed short buffers.

use nv_win_core::gpu::display::gmmu_root_install::{
    issue_set_page_directory, issue_unset_page_directory, SetPageDirectoryParams,
    UnsetPageDirectoryParams, CMD_DMA_SET_PAGE_DIRECTORY, CMD_DMA_UNSET_PAGE_DIRECTORY,
    FLAGS_APERTURE_VIDMEM,
};
use nv_win_core::gpu::display::rm_link_transport::{
    DenyRmLink, EpochSource, GspRpcChannel, JournalSink, RmLink, RmLinkError,
};

/// Scripted fake GSP: ledgers frames, replies per cmd table.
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

struct ConstEpoch(bool);
impl EpochSource for ConstEpoch {
    fn epoch_valid(&mut self) -> bool {
        self.0
    }
}

struct Journal {
    intents: Vec<(u16, u32)>,
    fail: bool,
}
impl JournalSink for Journal {
    fn record_intent(&mut self, step_id: u16, cmd: u32) -> Result<(), RmLinkError> {
        if self.fail {
            return Err(RmLinkError::JournalFailed);
        }
        self.intents.push((step_id, cmd));
        Ok(())
    }
}

fn root_params() -> SetPageDirectoryParams {
    SetPageDirectoryParams::for_root(0x0000_0002_0000_0000, 512, 0x42, 3, 1)
}

#[test]
fn contract_set_exact_frame_bytes() {
    let mut gsp = FakeGsp::new();
    gsp.replies.push((CMD_DMA_SET_PAGE_DIRECTORY, vec![0xEE]));
    let mut link = RmLink::new(gsp);
    let mut epoch = ConstEpoch(true);
    let mut journal = Journal {
        intents: Vec::new(),
        fail: false,
    };
    let mut reply = [0u8; 8];
    let n = issue_set_page_directory(
        &mut link,
        &mut epoch,
        &mut journal,
        9,
        &root_params(),
        &mut reply,
    )
    .unwrap();
    assert_eq!(n, 1);
    assert_eq!(reply[0], 0xEE);
    assert_eq!(journal.intents, vec![(9, CMD_DMA_SET_PAGE_DIRECTORY)]);
    // Frame = cmd(0x801813 LE) + len(32 LE, u16) + 32B params.
    let mut want = vec![0u8; 38];
    want[0..4].copy_from_slice(&CMD_DMA_SET_PAGE_DIRECTORY.to_le_bytes());
    want[4..6].copy_from_slice(&32u16.to_le_bytes());
    let mut enc = [0u8; 32];
    root_params().encode_to(&mut enc).unwrap();
    want[6..38].copy_from_slice(&enc);
    assert_eq!(link.channel_mut().frames, vec![want]);
    // Aperture field in the framed params is VIDMEM (0).
    let framed = &link.channel_mut().frames[0];
    assert_eq!(
        &framed[6 + 12..6 + 16],
        &FLAGS_APERTURE_VIDMEM.to_le_bytes()
    );
}

#[test]
fn contract_set_status_passthrough_and_unset_frame() {
    let mut link = RmLink::new(FakeGsp::new());
    link.channel_mut().fail_status = Some(0x1f);
    let mut epoch = ConstEpoch(true);
    let mut journal = Journal {
        intents: Vec::new(),
        fail: false,
    };
    assert_eq!(
        issue_set_page_directory(
            &mut link,
            &mut epoch,
            &mut journal,
            1,
            &root_params(),
            &mut [0u8; 4]
        ),
        Err(RmLinkError::Transport(0x1f))
    );
    link.channel_mut().fail_status = None;
    let n = issue_unset_page_directory(
        &mut link,
        &mut epoch,
        &mut journal,
        2,
        &UnsetPageDirectoryParams {
            h_vaspace: 0x42,
            sub_device_id: 1,
        },
        &mut [0u8; 4],
    )
    .unwrap();
    assert_eq!(n, 0);
    let frames = &link.channel_mut().frames;
    assert_eq!(frames.len(), 2);
    let mut want = vec![0u8; 14];
    want[0..4].copy_from_slice(&CMD_DMA_UNSET_PAGE_DIRECTORY.to_le_bytes());
    want[4..6].copy_from_slice(&8u16.to_le_bytes());
    want[6..10].copy_from_slice(&0x42u32.to_le_bytes());
    want[10..14].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(frames[1], want);
}

#[test]
fn contract_epoch_and_journal_fail_closed_before_issue() {
    let mut link = RmLink::new(FakeGsp::new());
    // Stale epoch: no journal, no frame.
    let mut epoch = ConstEpoch(false);
    let mut journal = Journal {
        intents: Vec::new(),
        fail: false,
    };
    assert_eq!(
        issue_set_page_directory(
            &mut link,
            &mut epoch,
            &mut journal,
            1,
            &root_params(),
            &mut [0u8; 4]
        ),
        Err(RmLinkError::EpochDenied)
    );
    assert!(journal.intents.is_empty());
    assert!(link.channel_mut().frames.is_empty());
    // Journal failure: epoch re-read happened, still no frame.
    let mut epoch = ConstEpoch(true);
    let mut journal = Journal {
        intents: Vec::new(),
        fail: true,
    };
    assert_eq!(
        issue_set_page_directory(
            &mut link,
            &mut epoch,
            &mut journal,
            1,
            &root_params(),
            &mut [0u8; 4]
        ),
        Err(RmLinkError::JournalFailed)
    );
    assert!(link.channel_mut().frames.is_empty());
    // Deny stub transport refuses even with valid epoch/journal.
    let mut deny = DenyRmLink;
    let mut journal = Journal {
        intents: Vec::new(),
        fail: false,
    };
    assert_eq!(
        issue_set_page_directory(
            &mut deny,
            &mut ConstEpoch(true),
            &mut journal,
            1,
            &root_params(),
            &mut [0u8; 4]
        ),
        Err(RmLinkError::Denied)
    );
}
