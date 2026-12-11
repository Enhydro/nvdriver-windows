//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` NVENC / NVDEC / OFA video
//! engine capability matrix and heap-free session allocator, with the
//! unlock-parity invariant that NVENC sessions are never artificially
//! capped below hardware capacity.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Clean-room open-header provenance (read-only
//! `~/nvdriver-ref/open-gpu-kernel-modules`):
//! - `src/common/sdk/nvidia/inc/class/cl2080_notification.h:308-395,408`
//!   (`NV2080_ENGINE_TYPE_NVDEC0`=BSP alias `0x13`, `NVENC0`=MSENC alias
//!   `0x1b`, `NVENC1=0x1c`, `NVENC2=0x1d`, `NVENC3=0x3f`, `OFA0=0x33`,
//!   `OFA1=0x3e`, `NVENC_SIZE=4`, `NVDEC_SIZE=8`, `OFA_SIZE=2`,
//!   non-contiguous `NV2080_ENGINE_TYPE_NVENC(i)` macro)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080nvenc.h:59,73,84`
//!   (`NV0080_CTRL_CMD_NVENC_GET_CAPS=0x801b01`, V2 `0x801b02`,
//!   `NV0080_CTRL_NVENC_CAPS_TBL_SIZE=6`)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080nvdec.h:62,80,106`
//!   (`NV0080_CTRL_CMD_NVDEC_GET_CAPS=0x801c01`, V2 `0x801c02`,
//!   `NV0080_CTRL_NVDEC_CAPS_TBL_SIZE=8`)
//! - Class headers in the same directory, line 27-34 defines:
//!   `clb0b0.h` (Maxwell decoder `0xb0b0`), `clc0b7.h` (Pascal encoder
//!   `0xc0b7`), `clc1b0.h`/`clc1b7.h` (Volta `0xc1b0`/`0xc1b7`),
//!   `clc2b0.h`/`clc2b7.h` (Turing `0xc2b0`/`0xc2b7`), `clc6b0.h`
//!   (Ampere decoder `0xc6b0`), `clc6fa.h` (Ampere OFA `0xc6fa`),
//!   `clc7b0.h`/`clc7b7.h`/`clc7fa.h` (Ada `0xc7b0`/`0xc7b7`/`0xc7fa`),
//!   `clc9b0.h`/`clc9b7.h`/`clc9fa.h` (Hopper `0xc9b0`/`0xc9b7`/`0xc9fa`),
//!   `clcdb0.h`/`clcdfa.h` (GB100 Blackwell `0xcdb0`/`0xcdfa`, pinned by
//!   the `__gb100_*` include guards in those files)
//! - Repo contracts: `video_falcon.rs` (`NVENC_MAX_CONCURRENT_SESSIONS`,
//!   class-id port), `ofa_nvjpg.rs` (Ampere/Ada/Hopper OFA classes),
//!   `rmapi/controls.rs` (`NVENC_SESSIONS_UNLIMITED = 0xFFFF`),
//!   `submit_model.rs` (`WddmEngineType` verified codes 2/3),
//!   `docs/PARITY_AND_UNLOCKS.md` (unlock-parity rule)

#[cfg(test)]
mod tests;

use super::chip_arch::ArchFamily;
use super::submit_model::WddmEngineType;

// ---------------------------------------------------------------------------
// NV2080 engine-type ordinals (cl2080_notification.h:308-395,408)
// ---------------------------------------------------------------------------
pub const NV2080_ENGINE_TYPE_BSP: u32 = 0x13;
pub const NV2080_ENGINE_TYPE_NVDEC0: u32 = NV2080_ENGINE_TYPE_BSP;
pub const NV2080_ENGINE_TYPE_NVDEC_SIZE: u32 = 8;
pub const NV2080_ENGINE_TYPE_MSENC: u32 = 0x1b;
pub const NV2080_ENGINE_TYPE_NVENC0: u32 = NV2080_ENGINE_TYPE_MSENC;
pub const NV2080_ENGINE_TYPE_NVENC1: u32 = 0x1c;
pub const NV2080_ENGINE_TYPE_NVENC2: u32 = 0x1d;
pub const NV2080_ENGINE_TYPE_NVENC3: u32 = 0x3f;
pub const NV2080_ENGINE_TYPE_NVENC_SIZE: u32 = 4;
pub const NV2080_ENGINE_TYPE_OFA0: u32 = 0x33;
pub const NV2080_ENGINE_TYPE_OFA1: u32 = 0x3e;
pub const NV2080_ENGINE_TYPE_OFA_SIZE: u32 = 2;
pub const NV2080_ENGINE_TYPE_LAST: u32 = 0x54;

/// `NV2080_ENGINE_TYPE_NVDEC(i)` (`cl2080_notification.h:413`): contiguous.
pub const fn nvdec_engine_type(instance: u32) -> Option<u32> {
    if instance < NV2080_ENGINE_TYPE_NVDEC_SIZE {
        Some(NV2080_ENGINE_TYPE_NVDEC0 + instance)
    } else {
        None
    }
}

/// `NV2080_ENGINE_TYPE_NVENC(i)` (`cl2080_notification.h:408`): instances
/// 0..=2 are contiguous from `NVENC0`; instance 3 is `NVENC3` at `0x3f`.
pub const fn nvenc_engine_type(instance: u32) -> Option<u32> {
    match instance {
        0 => Some(NV2080_ENGINE_TYPE_NVENC0),
        1 => Some(NV2080_ENGINE_TYPE_NVENC1),
        2 => Some(NV2080_ENGINE_TYPE_NVENC2),
        3 => Some(NV2080_ENGINE_TYPE_NVENC3),
        _ => None,
    }
}

/// `NV2080_ENGINE_TYPE_OFA(i)`: instance 0 at `0x33`, instance 1 at `0x3e`.
pub const fn ofa_engine_type(instance: u32) -> Option<u32> {
    match instance {
        0 => Some(NV2080_ENGINE_TYPE_OFA0),
        1 => Some(NV2080_ENGINE_TYPE_OFA1),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// NVENC / NVDEC capability-table controls (ctrl0080nvenc.h, ctrl0080nvdec.h)
// The caps-table bit semantics are not present in the open headers; the
// per-codec matrix below is generation knowledge and runtime discovery
// must use these GET_CAPS tables (see docs/VIDEO_ENGINE_MODEL.md).
// ---------------------------------------------------------------------------
pub const NV0080_CTRL_CMD_NVENC_GET_CAPS: u32 = 0x0080_1b01;
pub const NV0080_CTRL_CMD_NVENC_GET_CAPS_V2: u32 = 0x0080_1b02;
pub const NV0080_CTRL_NVENC_CAPS_TBL_SIZE: usize = 6;
pub const NV0080_CTRL_CMD_NVDEC_GET_CAPS: u32 = 0x0080_1c01;
pub const NV0080_CTRL_CMD_NVDEC_GET_CAPS_V2: u32 = 0x0080_1c02;
pub const NV0080_CTRL_NVDEC_CAPS_TBL_SIZE: usize = 8;

/// Unlocked NVENC session ceiling reported to the driver stack. Mirrors
/// `crate::rmapi::controls::NVENC_SESSIONS_UNLIMITED`; there is no
/// artificial consumer 3/5/8-session cap anywhere in this model.
pub const NVENC_SESSIONS_UNLIMITED: u32 = 0xFFFF;

/// Fixed heap-free session-table capacity (model storage bound, distinct
/// from the advertised NVENC session ceiling above).
pub const MAX_VIDEO_SESSION_SLOTS: usize = 64;

// ---------------------------------------------------------------------------
// Codecs and engine kinds
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
}

impl VideoCodec {
    pub const MASK_H264: u32 = 1 << 0;
    pub const MASK_HEVC: u32 = 1 << 1;
    pub const MASK_AV1: u32 = 1 << 2;
    pub const MASK_VP9: u32 = 1 << 3;

    pub const fn mask(self) -> u32 {
        match self {
            Self::H264 => Self::MASK_H264,
            Self::Hevc => Self::MASK_HEVC,
            Self::Av1 => Self::MASK_AV1,
            Self::Vp9 => Self::MASK_VP9,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoEngineKind {
    Encode,
    Decode,
    Ofa,
}

impl VideoEngineKind {
    /// WDDM classification seam (`submit_model::WddmEngineType` verified
    /// codes: VideoDecode=2, VideoEncode=3). OFA has no verified numeric
    /// WDDM code in the repo contracts, so it maps to `None`.
    pub const fn wddm_engine_type(self) -> Option<WddmEngineType> {
        match self {
            Self::Encode => Some(WddmEngineType::VideoEncode),
            Self::Decode => Some(WddmEngineType::VideoDecode),
            Self::Ofa => None,
        }
    }

    /// `NV2080_ENGINE_TYPE_*` ordinal for an engine instance.
    pub const fn engine_type_2080(self, instance: u32) -> Option<u32> {
        match self {
            Self::Encode => nvenc_engine_type(instance),
            Self::Decode => nvdec_engine_type(instance),
            Self::Ofa => ofa_engine_type(instance),
        }
    }
}

// ---------------------------------------------------------------------------
// Per-architecture capability matrix
// ---------------------------------------------------------------------------
/// Generation capability row. Instance counts are generation maxima;
/// per-SKU presence is discovered at runtime via the
/// `NV2080_CTRL_CMD_GPU_GET_ENGINES_V2` engine-caps bitmask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEngineCaps {
    pub arch: ArchFamily,
    pub nvenc_count: u8,
    pub nvdec_count: u8,
    pub ofa_count: u8,
    pub nvenc_codecs: u32,
    pub nvdec_codecs: u32,
}

impl VideoEngineCaps {
    pub const fn instance_count(self, kind: VideoEngineKind) -> u8 {
        match kind {
            VideoEngineKind::Encode => self.nvenc_count,
            VideoEngineKind::Decode => self.nvdec_count,
            VideoEngineKind::Ofa => self.ofa_count,
        }
    }

    pub const fn supports_codec(self, kind: VideoEngineKind, codec: VideoCodec) -> bool {
        let mask = match kind {
            VideoEngineKind::Encode => self.nvenc_codecs,
            VideoEngineKind::Decode => self.nvdec_codecs,
            // OFA is not codec-based; support is presence-only.
            VideoEngineKind::Ofa => return self.ofa_count > 0,
        };
        (mask & codec.mask()) != 0
    }
}

/// Capability matrix for Maxwell..Rubin. Rubin values are zeroed: no
/// generation data is established in the open headers or repo contracts.
pub const fn caps_for(arch: ArchFamily) -> VideoEngineCaps {
    use VideoCodec::{Av1, Hevc, Vp9, H264};
    const fn row(
        arch: ArchFamily,
        nvenc_count: u8,
        nvdec_count: u8,
        ofa_count: u8,
        nvenc_codecs: u32,
        nvdec_codecs: u32,
    ) -> VideoEngineCaps {
        VideoEngineCaps {
            arch,
            nvenc_count,
            nvdec_count,
            ofa_count,
            nvenc_codecs,
            nvdec_codecs,
        }
    }
    match arch {
        ArchFamily::Maxwell1 => row(arch, 1, 1, 0, H264.mask(), H264.mask()),
        ArchFamily::Maxwell2 => row(
            arch,
            1,
            1,
            0,
            H264.mask(),
            H264.mask() | Hevc.mask() | Vp9.mask(),
        ),
        ArchFamily::Pascal => row(
            arch,
            1,
            1,
            0,
            H264.mask() | Hevc.mask(),
            H264.mask() | Hevc.mask() | Vp9.mask(),
        ),
        ArchFamily::Volta => row(
            arch,
            1,
            1,
            0,
            H264.mask() | Hevc.mask(),
            H264.mask() | Hevc.mask() | Vp9.mask(),
        ),
        ArchFamily::Turing => row(
            arch,
            1,
            1,
            1,
            H264.mask() | Hevc.mask() | Vp9.mask(),
            H264.mask() | Hevc.mask() | Vp9.mask(),
        ),
        ArchFamily::Ampere => row(
            arch,
            2,
            1,
            1,
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
        ),
        ArchFamily::Hopper => row(
            arch,
            1,
            1,
            1,
            H264.mask() | Hevc.mask() | Vp9.mask(),
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
        ),
        ArchFamily::Ada => row(
            arch,
            2,
            1,
            1,
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
        ),
        ArchFamily::Blackwell1 => row(
            arch,
            1,
            1,
            1,
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
        ),
        ArchFamily::Blackwell2 => row(
            arch,
            2,
            1,
            1,
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
            H264.mask() | Hevc.mask() | Av1.mask() | Vp9.mask(),
        ),
        ArchFamily::Rubin => row(arch, 0, 0, 0, 0, 0),
    }
}

/// Advertised concurrent-session ceiling. NVENC reports
/// `NVENC_SESSIONS_UNLIMITED` on every architecture with an encoder
/// (unlock parity); decode/OFA report the model table capacity.
pub const fn max_sessions(arch: ArchFamily, kind: VideoEngineKind) -> u32 {
    let caps = caps_for(arch);
    if caps.instance_count(kind) == 0 {
        return 0;
    }
    match kind {
        VideoEngineKind::Encode => NVENC_SESSIONS_UNLIMITED,
        VideoEngineKind::Decode | VideoEngineKind::Ofa => MAX_VIDEO_SESSION_SLOTS as u32,
    }
}

/// RM/GSP-RM class ID for an engine instance where the open headers (or
/// the repo `video_falcon` port, Maxwell encoder) establish it; `None`
/// where the mapping is unverified (Pascal decoder, Blackwell encoder
/// and Blackwell2/Rubin rows). See docs/VIDEO_ENGINE_MODEL.md.
pub const fn class_id(arch: ArchFamily, kind: VideoEngineKind, instance: u32) -> Option<u32> {
    if instance >= caps_for(arch).instance_count(kind) as u32 {
        return None;
    }
    match kind {
        VideoEngineKind::Encode => match arch {
            ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Some(0xb0b7),
            ArchFamily::Pascal => Some(0xc0b7),
            ArchFamily::Volta => Some(0xc1b7),
            ArchFamily::Turing => Some(0xc2b7),
            ArchFamily::Ampere | ArchFamily::Ada => Some(0xc7b7),
            ArchFamily::Hopper => Some(0xc9b7),
            ArchFamily::Blackwell1 | ArchFamily::Blackwell2 | ArchFamily::Rubin => None,
        },
        VideoEngineKind::Decode => match arch {
            ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Some(0xb0b0),
            ArchFamily::Pascal => None,
            ArchFamily::Volta => Some(0xc1b0),
            ArchFamily::Turing => Some(0xc2b0),
            ArchFamily::Ampere => Some(0xc6b0),
            ArchFamily::Ada => Some(0xc7b0),
            ArchFamily::Hopper => Some(0xc9b0),
            ArchFamily::Blackwell1 => Some(0xcdb0),
            ArchFamily::Blackwell2 | ArchFamily::Rubin => None,
        },
        VideoEngineKind::Ofa => match arch {
            ArchFamily::Ampere => Some(0xc6fa),
            ArchFamily::Ada => Some(0xc7fa),
            ArchFamily::Hopper => Some(0xc9fa),
            ArchFamily::Blackwell1 => Some(0xcdfa),
            _ => None,
        },
    }
}

// ---------------------------------------------------------------------------
// Fixed-capacity session allocator
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSessionError {
    UnsupportedEngine,
    UnsupportedCodec,
    InvalidInstance,
    InvalidArgument,
    TableFull,
    UnknownSession,
    Busy,
    NoOutstandingWork,
    OutOfOrderCompletion,
    SequenceOverflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubmitReceipt {
    pub session_id: u32,
    pub kind: VideoEngineKind,
    pub engine_type_2080: u32,
    pub wddm_engine_type: Option<WddmEngineType>,
    pub seq: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VideoSession {
    id: u32,
    kind: VideoEngineKind,
    codec: Option<VideoCodec>,
    instance: u8,
    next_submit_seq: u64,
    next_complete_seq: u64,
    outstanding: u32,
}

/// Heap-free fixed-capacity session table. Session IDs are monotonic
/// from 1 and never reused, so stale IDs fail closed as unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSessionTable {
    slots: [Option<VideoSession>; MAX_VIDEO_SESSION_SLOTS],
    next_id: u32,
}

impl VideoSessionTable {
    pub const fn new() -> Self {
        Self {
            slots: [None; MAX_VIDEO_SESSION_SLOTS],
            next_id: 1,
        }
    }

    /// Allocate a session on `caps` for `kind`/`instance`. Encode and
    /// Decode require a supported `codec`; OFA requires `codec: None`.
    pub fn allocate(
        &mut self,
        caps: VideoEngineCaps,
        kind: VideoEngineKind,
        instance: u8,
        codec: Option<VideoCodec>,
    ) -> Result<u32, VideoSessionError> {
        if caps.instance_count(kind) == 0 {
            return Err(VideoSessionError::UnsupportedEngine);
        }
        if instance >= caps.instance_count(kind) {
            return Err(VideoSessionError::InvalidInstance);
        }
        match kind {
            VideoEngineKind::Ofa => {
                if codec.is_some() {
                    return Err(VideoSessionError::UnsupportedCodec);
                }
            }
            VideoEngineKind::Encode | VideoEngineKind::Decode => match codec {
                Some(codec) if caps.supports_codec(kind, codec) => {}
                _ => return Err(VideoSessionError::UnsupportedCodec),
            },
        }
        let id = self.next_id;
        let Some(next) = id.checked_add(1) else {
            return Err(VideoSessionError::SequenceOverflow);
        };
        let session = VideoSession {
            id,
            kind,
            codec,
            instance,
            next_submit_seq: 1,
            next_complete_seq: 1,
            outstanding: 0,
        };
        match self.slots.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => {
                *slot = Some(session);
                self.next_id = next;
                Ok(id)
            }
            None => Err(VideoSessionError::TableFull),
        }
    }

    fn find_mut(&mut self, session_id: u32) -> Option<&mut VideoSession> {
        self.slots
            .iter_mut()
            .flatten()
            .find(|session| session.id == session_id)
    }

    /// Record one push submission; returns the in-order completion
    /// sequence token plus the submit-model/WDDM seam fields.
    pub fn submit(
        &mut self,
        session_id: u32,
        push_dwords: u32,
    ) -> Result<SubmitReceipt, VideoSessionError> {
        if push_dwords == 0 {
            return Err(VideoSessionError::InvalidArgument);
        }
        let session = self
            .find_mut(session_id)
            .ok_or(VideoSessionError::UnknownSession)?;
        let engine_type_2080 = session
            .kind
            .engine_type_2080(u32::from(session.instance))
            .ok_or(VideoSessionError::InvalidInstance)?;
        let seq = session.next_submit_seq;
        let next = seq
            .checked_add(1)
            .ok_or(VideoSessionError::SequenceOverflow)?;
        let outstanding = session
            .outstanding
            .checked_add(1)
            .ok_or(VideoSessionError::SequenceOverflow)?;
        session.next_submit_seq = next;
        session.outstanding = outstanding;
        Ok(SubmitReceipt {
            session_id,
            kind: session.kind,
            engine_type_2080,
            wddm_engine_type: session.kind.wddm_engine_type(),
            seq,
        })
    }

    /// Complete the oldest outstanding submission (`seq` must be the
    /// next in-order completion token for the session).
    pub fn complete(&mut self, session_id: u32, seq: u64) -> Result<(), VideoSessionError> {
        let session = self
            .find_mut(session_id)
            .ok_or(VideoSessionError::UnknownSession)?;
        if session.outstanding == 0 {
            return Err(VideoSessionError::NoOutstandingWork);
        }
        if seq != session.next_complete_seq {
            return Err(VideoSessionError::OutOfOrderCompletion);
        }
        session.next_complete_seq = seq
            .checked_add(1)
            .ok_or(VideoSessionError::SequenceOverflow)?;
        session.outstanding -= 1;
        Ok(())
    }

    /// Destroy an idle session. Busy sessions (outstanding work) stay
    /// allocated so the caller drains or resets explicitly.
    pub fn destroy(&mut self, session_id: u32) -> Result<(), VideoSessionError> {
        let found = self
            .slots
            .iter_mut()
            .find(|slot| matches!(slot, Some(session) if session.id == session_id));
        match found {
            Some(slot) => {
                if slot.map_or(0, |session| session.outstanding) > 0 {
                    return Err(VideoSessionError::Busy);
                }
                *slot = None;
                Ok(())
            }
            None => Err(VideoSessionError::UnknownSession),
        }
    }

    /// Free every session (e.g. engine reset); returns how many were freed.
    /// The ID counter stays monotonic so pre-reset IDs remain unknown.
    pub fn reset(&mut self) -> usize {
        let mut freed = 0usize;
        for slot in self.slots.iter_mut() {
            if slot.take().is_some() {
                freed += 1;
            }
        }
        freed
    }

    pub fn active_count(&self, kind: Option<VideoEngineKind>) -> usize {
        self.slots
            .iter()
            .flatten()
            .filter(|session| kind.is_none() || kind == Some(session.kind))
            .count()
    }

    pub fn outstanding(&self, session_id: u32) -> Option<u32> {
        self.slots
            .iter()
            .flatten()
            .find(|session| session.id == session_id)
            .map(|session| session.outstanding)
    }
}

impl Default for VideoSessionTable {
    fn default() -> Self {
        Self::new()
    }
}
