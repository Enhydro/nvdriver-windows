//! Read-only display-state codecs for GA104 (Ampere).
//!
//! Byte-exact little-endian encoders/decoders for the `NV0073` display
//! controls used to observe live head/SOR/DP state without submitting any
//! method to the display engine. Pure `#![no_std]`, `#![forbid(unsafe_code)]`,
//! zero heap, no panics, bounds-checked (`None`/`Err` on short buffers,
//! never indexing that can panic).
//!
//! Open-header sources live under
//! `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/` in the read-only
//! reference checkout. Each constant cites its header file and line.

use nv_win_abi::le::{u32_at, u64_at};
use nv_win_abi::NvStatus;

// source: ctrl/ctrl0073/ctrl0073system.h:660
pub const NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE: u32 = 0x73010c;
// source: ctrl/ctrl0073/ctrl0073system.h:311
pub const NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED: u32 = 0x730107;
// source: ctrl/ctrl0073/ctrl0073system.h:393
pub const NV0073_CTRL_CMD_SYSTEM_GET_CONNECT_STATE: u32 = 0x730108;
// source: ctrl/ctrl0073/ctrl0073system.h:188
pub const NV0073_CTRL_CMD_SYSTEM_GET_SCANLINE: u32 = 0x730104;
// source: ctrl/ctrl0073/ctrl0073system.h:231
pub const NV0073_CTRL_CMD_SYSTEM_GET_VBLANK_COUNTER: u32 = 0x730105;
// source: ctrl/ctrl0073/ctrl0073system.h:2664
pub const NV0073_CTRL_CMD_SYSTEM_GET_RASTER_FRAME_LINE_PIXEL: u32 = 0x7301a5;
// source: ctrl/ctrl0073/ctrl0073system.h:2620
pub const NV0073_CTRL_CMD_SYSTEM_GSYNC_GET_EXACT_PIXEL_CLOCK: u32 = 0x7301a6;
// source: ctrl/ctrl0073/ctrl0073system.h:1139
pub const NV0073_CTRL_CMD_SYSTEM_GET_CONNECTOR_TABLE: u32 = 0x73011d;
// source: ctrl/ctrl0073/ctrl0073specific.h:66
pub const NV0073_CTRL_CMD_SPECIFIC_GET_TYPE: u32 = 0x730240;
// source: ctrl/ctrl0073/ctrl0073specific.h:145
pub const NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2: u32 = 0x730245;
// source: ctrl/ctrl0073/ctrl0073specific.h:392
pub const NV0073_CTRL_CMD_SPECIFIC_GET_CONNECTOR_DATA: u32 = 0x730250;
// source: ctrl/ctrl0073/ctrl0073specific.h:2035
pub const NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO: u32 = 0x73028b;
// source: ctrl/ctrl0073/ctrl0073dfp.h:123
pub const NV0073_CTRL_CMD_DFP_GET_INFO: u32 = 0x731140;
// source: ctrl/ctrl0073/ctrl0073dp.h:1319
pub const NV0073_CTRL_CMD_DP_GET_LINK_CONFIG: u32 = 0x731360;
// source: ctrl/ctrl0073/ctrl0073dp.h:441
pub const NV0073_CTRL_CMD_DP_CTRL: u32 = 0x731343;
// source: ctrl/ctrl0073/ctrl0073specific.h:395
pub const NV0073_CTRL_MAX_CONNECTORS: usize = 4;
// source: ctrl/ctrl0073/ctrl0073system.h:1142 (MAX_ENTRIES 16)
pub const NV0073_CTRL_SYSTEM_GET_CONNECTOR_TABLE_MAX_ENTRIES: usize = 16;
// source: inc/nvlimits.h:52
pub const NV_MAX_HEADS: usize = 4;
// source: ctrl/ctrl0073/ctrl0073specific.h:147
pub const NV0073_CTRL_SPECIFIC_GET_EDID_MAX_EDID_BYTES: usize = 2048;

/// R620 open-gpu layout: 5 x u32 with `staleSorIndex`
/// (`ctrl0073system.h:660-670`). Kept as the default for existing callers.
pub const SYSTEM_GET_ACTIVE_SIZE_R620: usize = 20;
/// R570 nouveau layout: 4 x u32, no `staleSorIndex`
/// (`r570/nvrm/disp.h:213-219`). The KMD's GSP-RM is R570; the 16-byte
/// variant is a probe candidate, not the default.
pub const SYSTEM_GET_ACTIVE_SIZE_R570: usize = 16;
/// Default (R620) layout used by the current codec; no default change.
pub const SYSTEM_GET_ACTIVE_SIZE: usize = SYSTEM_GET_ACTIVE_SIZE_R620;
pub const SYSTEM_GET_SUPPORTED_SIZE: usize = 12;
/// `NV0073_CTRL_SYSTEM_GET_NUM_HEADS_PARAMS` (`ctrl0073system.h:137-141`):
/// 12 B = subDeviceInstance + flags + numHeads.
pub const SYSTEM_GET_NUM_HEADS_SIZE: usize = 12;
pub const SYSTEM_GET_CONNECT_STATE_SIZE: usize = 16;
pub const SYSTEM_GET_SCANLINE_SIZE: usize = 20;
pub const SYSTEM_GET_VBLANK_COUNTER_SIZE: usize = 16;
pub const SYSTEM_GSYNC_PIXEL_CLOCK_SIZE: usize = 24;
pub const SPECIFIC_GET_TYPE_SIZE: usize = 12;
pub const SPECIFIC_CONNECTOR_DATA_SIZE: usize = 72;
pub const SPECIFIC_OR_GET_INFO_SIZE: usize = 56;
pub const DFP_GET_INFO_SIZE: usize = 16;
pub const DP_GET_LINK_CONFIG_SIZE: usize = 24;
pub const SPECIFIC_GET_EDID_PREFIX_SIZE: usize = 16;
pub const SYSTEM_CONNECTOR_TABLE_SIZE: usize = 268;

/// Readback decode failure (maps to an `NvStatus` for the RM path).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadbackError {
    ShortBuffer,
    BadCount,
    BadDisplayCount,
}

impl ReadbackError {
    pub const fn to_nv_status(self) -> NvStatus {
        match self {
            Self::ShortBuffer => NvStatus::INVALID_ARGUMENT,
            Self::BadCount => NvStatus::INVALID_ARGUMENT,
            Self::BadDisplayCount => NvStatus::INVALID_ARGUMENT,
        }
    }
}

fn write_u32_le(out: &mut [u8], off: usize, v: u32) -> bool {
    let end = match off.checked_add(4) {
        Some(e) => e,
        None => return false,
    };
    let slot = match out.get_mut(off..end) {
        Some(s) => s,
        None => return false,
    };
    let bytes = v.to_le_bytes();
    slot[0] = bytes[0];
    slot[1] = bytes[1];
    slot[2] = bytes[2];
    slot[3] = bytes[3];
    true
}

fn write_u64_le(out: &mut [u8], off: usize, v: u64) -> bool {
    let end = match off.checked_add(8) {
        Some(e) => e,
        None => return false,
    };
    let slot = match out.get_mut(off..end) {
        Some(s) => s,
        None => return false,
    };
    let bytes = v.to_le_bytes();
    for (dst, src) in slot.iter_mut().zip(bytes.iter()) {
        *dst = *src;
    }
    true
}

fn write_u8(out: &mut [u8], off: usize, v: u8) -> bool {
    match out.get_mut(off) {
        Some(b) => {
            *b = v;
            true
        }
        None => false,
    }
}

/// `SYSTEM_GET_ACTIVE` request: subdevice, head, flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemGetActiveReq {
    pub subdevice: u32,
    pub head: u32,
    pub flags: u32,
}

/// `SYSTEM_GET_ACTIVE` reply: displayId + stale SOR index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemGetActiveReply {
    pub display_id: u32,
    pub stale_sor_index: u32,
}

pub fn encode_system_get_active(req: &SystemGetActiveReq, out: &mut [u8]) -> Option<usize> {
    if out.len() < SYSTEM_GET_ACTIVE_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, req.subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, req.head) {
        return None;
    }
    if !write_u32_le(out, 8, req.flags) {
        return None;
    }
    if !write_u32_le(out, 12, 0) {
        return None;
    }
    if !write_u32_le(out, 16, 0) {
        return None;
    }
    Some(SYSTEM_GET_ACTIVE_SIZE)
}

pub fn decode_system_get_active_reply(buf: &[u8]) -> Option<SystemGetActiveReply> {
    if buf.len() < SYSTEM_GET_ACTIVE_SIZE {
        return None;
    }
    Some(SystemGetActiveReply {
        display_id: u32_at(buf, 12)?,
        stale_sor_index: u32_at(buf, 16)?,
    })
}

/// `SYSTEM_GET_ACTIVE` wire layout. R570 is the KMD's GSP-RM generation;
/// R620 adds the GOP-stale `staleSorIndex` output. This is a probe API:
/// the default encoder/decoder above stay on R620.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GetActiveWireFormat {
    R570,
    R620,
}

impl GetActiveWireFormat {
    pub const fn size(self) -> usize {
        match self {
            Self::R570 => SYSTEM_GET_ACTIVE_SIZE_R570,
            Self::R620 => SYSTEM_GET_ACTIVE_SIZE_R620,
        }
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::R570 => 0,
            Self::R620 => 1,
        }
    }

    pub const fn has_stale_sor(self) -> bool {
        match self {
            Self::R570 => false,
            Self::R620 => true,
        }
    }
}

/// One `SYSTEM_GET_ACTIVE` probe result. `reply_len` is the caller's exact
/// RPC reply slice length, so the first run can distinguish "16-byte request
/// returned 0x1f" from "20-byte request returned 0x1f" without guessing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GetActiveProbeResult {
    pub format: GetActiveWireFormat,
    pub head: u32,
    pub status: u32,
    pub reply_len: u16,
    pub display_id: u32,
    pub stale_sor_index: u32,
    pub decoded: bool,
}

impl GetActiveProbeResult {
    /// Evidence words for a change-only klog record (four u64 fields):
    /// `a = format<<56 | head<<48 | reply_len<<32 | status`,
    /// `b = display_id`, `c = stale_sor_index`,
    /// `d = decoded | expected_size<<8`.
    pub const fn klog_words(&self) -> [u64; 4] {
        let a = ((self.format.code() as u64) << 56)
            | (((self.head & 0xff) as u64) << 48)
            | ((self.reply_len as u64) << 32)
            | (self.status as u64);
        let d = (self.decoded as u64) | ((self.format.size() as u64) << 8);
        [a, self.display_id as u64, self.stale_sor_index as u64, d]
    }
}

/// Encode the request in the selected wire layout. R570 is 16 bytes, R620 is
/// 20 bytes; both zero the output-only fields. A short buffer fails closed.
pub fn encode_system_get_active_variant(
    req: &SystemGetActiveReq,
    format: GetActiveWireFormat,
    out: &mut [u8],
) -> Option<usize> {
    let size = format.size();
    if out.len() < size {
        return None;
    }
    if !write_u32_le(out, 0, req.subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, req.head) {
        return None;
    }
    if !write_u32_le(out, 8, req.flags) {
        return None;
    }
    if !write_u32_le(out, 12, 0) {
        return None;
    }
    if format.has_stale_sor() && !write_u32_le(out, 16, 0) {
        return None;
    }
    Some(size)
}

/// Decode one probe reply and record the layout, status, reply length and
/// decoded fields. A short reply is not guessed: `decoded=false`, the status
/// is preserved, and `display_id`/`stale_sor_index` stay zero.
pub fn decode_system_get_active_probe(
    format: GetActiveWireFormat,
    head: u32,
    status: u32,
    reply: &[u8],
) -> GetActiveProbeResult {
    let required = format.size();
    let decoded = reply.len() >= required;
    let display_id = if decoded {
        u32_at(reply, 12).unwrap_or(0)
    } else {
        0
    };
    let stale_sor_index = if decoded && format.has_stale_sor() {
        u32_at(reply, 16).unwrap_or(0)
    } else {
        0
    };
    let reply_len = if reply.len() > u16::MAX as usize {
        u16::MAX
    } else {
        reply.len() as u16
    };
    GetActiveProbeResult {
        format,
        head,
        status,
        reply_len,
        display_id,
        stale_sor_index,
        decoded,
    }
}

/// `ctrl0073system.h:405-416`. `METHOD` bits 1:0 = CACHED (1), `DDC` bit 4 = DISABLE,
/// `LOAD` bit 5 = DISABLE. A presence poll that does not touch DDC or load-detect.
pub const CONNECT_STATE_FLAGS_CACHED_NO_DDC: u32 = 0x0000_0001 | (1 << 4) | (1 << 5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemGetSupportedReply {
    pub display_mask: u32,
    pub display_mask_ddc: u32,
}

pub fn encode_system_get_supported(subdevice: u32, out: &mut [u8]) -> Option<usize> {
    if out.len() < SYSTEM_GET_SUPPORTED_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, subdevice) || !write_u32_le(out, 4, 0) || !write_u32_le(out, 8, 0) {
        return None;
    }
    Some(SYSTEM_GET_SUPPORTED_SIZE)
}

/// `SYSTEM_GET_NUM_HEADS` reply: usable head count (`numHeads`@8,
/// `ctrl0073system.h:100-141`; gcc-verified offset in
/// `docs/GATE5_INPUT_READBACKS.md` §3).
pub fn decode_num_heads_reply(buf: &[u8]) -> Option<u32> {
    if buf.len() < SYSTEM_GET_NUM_HEADS_SIZE {
        return None;
    }
    u32_at(buf, 8)
}

pub fn decode_system_get_supported_reply(buf: &[u8]) -> Option<SystemGetSupportedReply> {
    if buf.len() < SYSTEM_GET_SUPPORTED_SIZE {
        return None;
    }
    Some(SystemGetSupportedReply {
        display_mask: u32_at(buf, 4)?,
        display_mask_ddc: u32_at(buf, 8)?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectStateReply {
    pub display_mask: u32,
    pub retry_time_ms: u32,
}

pub fn encode_connect_state(
    subdevice: u32,
    flags: u32,
    display_mask: u32,
    out: &mut [u8],
) -> Option<usize> {
    if out.len() < SYSTEM_GET_CONNECT_STATE_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, subdevice)
        || !write_u32_le(out, 4, flags)
        || !write_u32_le(out, 8, display_mask)
        || !write_u32_le(out, 12, 0)
    {
        return None;
    }
    Some(SYSTEM_GET_CONNECT_STATE_SIZE)
}

pub fn decode_connect_state_reply(buf: &[u8]) -> Option<ConnectStateReply> {
    if buf.len() < SYSTEM_GET_CONNECT_STATE_SIZE {
        return None;
    }
    Some(ConnectStateReply {
        display_mask: u32_at(buf, 8)?,
        retry_time_ms: u32_at(buf, 12)?,
    })
}

pub fn encode_specific_get_type(subdevice: u32, display_id: u32, out: &mut [u8]) -> Option<usize> {
    if out.len() < SPECIFIC_GET_TYPE_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, subdevice)
        || !write_u32_le(out, 4, display_id)
        || !write_u32_le(out, 8, 0)
    {
        return None;
    }
    Some(SPECIFIC_GET_TYPE_SIZE)
}

pub fn decode_specific_get_type_reply(buf: &[u8]) -> Option<u32> {
    if buf.len() < SPECIFIC_GET_TYPE_SIZE {
        return None;
    }
    u32_at(buf, 8)
}

/// `SPECIFIC_GET_CONNECTOR_DATA` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectorDataReq {
    pub subdevice: u32,
    pub display_id: u32,
}

/// One connector entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectorEntry {
    pub index: u32,
    pub conn_type: u32,
    pub location: u32,
}

/// `SPECIFIC_GET_CONNECTOR_DATA` reply (bounded, max 4 entries).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectorDataReply {
    pub flags: u32,
    pub ddc_partners: u32,
    pub count: usize,
    pub entries: [ConnectorEntry; NV0073_CTRL_MAX_CONNECTORS],
    pub platform: u32,
}

pub fn encode_connector_data_req(req: &ConnectorDataReq, out: &mut [u8]) -> Option<usize> {
    if out.len() < SPECIFIC_CONNECTOR_DATA_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, req.subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, req.display_id) {
        return None;
    }
    let mut i = 8;
    while i < SPECIFIC_CONNECTOR_DATA_SIZE {
        if !write_u8(out, i, 0) {
            return None;
        }
        i += 1;
    }
    Some(SPECIFIC_CONNECTOR_DATA_SIZE)
}

pub fn decode_connector_data_reply(buf: &[u8]) -> Result<ConnectorDataReply, ReadbackError> {
    if buf.len() < SPECIFIC_CONNECTOR_DATA_SIZE {
        return Err(ReadbackError::ShortBuffer);
    }
    let flags = u32_at(buf, 8).ok_or(ReadbackError::ShortBuffer)?;
    let ddc = u32_at(buf, 12).ok_or(ReadbackError::ShortBuffer)?;
    let count_raw = u32_at(buf, 16).ok_or(ReadbackError::ShortBuffer)?;
    if count_raw > NV0073_CTRL_MAX_CONNECTORS as u32 {
        return Err(ReadbackError::BadCount);
    }
    let count = count_raw as usize;
    let mut entries = [ConnectorEntry {
        index: 0,
        conn_type: 0,
        location: 0,
    }; NV0073_CTRL_MAX_CONNECTORS];
    for (i, slot) in entries.iter_mut().take(count).enumerate() {
        let base = 20 + i * 12;
        let index = u32_at(buf, base).ok_or(ReadbackError::ShortBuffer)?;
        let ctype = u32_at(buf, base + 4).ok_or(ReadbackError::ShortBuffer)?;
        let loc = u32_at(buf, base + 8).ok_or(ReadbackError::ShortBuffer)?;
        *slot = ConnectorEntry {
            index,
            conn_type: ctype,
            location: loc,
        };
    }
    let platform = u32_at(buf, 68).ok_or(ReadbackError::ShortBuffer)?;
    Ok(ConnectorDataReply {
        flags,
        ddc_partners: ddc,
        count,
        entries,
        platform,
    })
}

/// `DP_GET_LINK_CONFIG` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpLinkConfigReq {
    pub subdevice: u32,
    pub display_id: u32,
}

/// `DP_GET_LINK_CONFIG` reply (trained transmitter state).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpLinkConfigReply {
    pub lane_count: u32,
    pub link_bw: u32,
    pub dp2_link_bw: u32,
    pub fec_enabled: bool,
}

pub fn encode_dp_link_config_req(req: &DpLinkConfigReq, out: &mut [u8]) -> Option<usize> {
    if out.len() < DP_GET_LINK_CONFIG_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, req.subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, req.display_id) {
        return None;
    }
    let mut i = 8;
    while i < DP_GET_LINK_CONFIG_SIZE {
        if !write_u8(out, i, 0) {
            return None;
        }
        i += 1;
    }
    Some(DP_GET_LINK_CONFIG_SIZE)
}

pub fn decode_dp_link_config_reply(buf: &[u8]) -> Option<DpLinkConfigReply> {
    if buf.len() < DP_GET_LINK_CONFIG_SIZE {
        return None;
    }
    let fec_byte = *buf.get(20)?;
    Some(DpLinkConfigReply {
        lane_count: u32_at(buf, 8)?,
        link_bw: u32_at(buf, 12)?,
        dp2_link_bw: u32_at(buf, 16)?,
        fec_enabled: fec_byte != 0,
    })
}

/// `SPECIFIC_OR_GET_INFO` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrGetInfoReq {
    pub subdevice: u32,
    pub display_id: u32,
}

/// `SPECIFIC_OR_GET_INFO` reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrGetInfoReply {
    pub index: u32,
    pub or_type: u32,
    pub protocol: u32,
    pub dcb_index: u32,
    pub vbios_address: u64,
    pub lit_by_vbios: bool,
    pub disp_dynamic: bool,
}

pub fn encode_or_get_info_req(req: &OrGetInfoReq, out: &mut [u8]) -> Option<usize> {
    if out.len() < SPECIFIC_OR_GET_INFO_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, req.subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, req.display_id) {
        return None;
    }
    let mut i = 8;
    while i < SPECIFIC_OR_GET_INFO_SIZE {
        if !write_u8(out, i, 0) {
            return None;
        }
        i += 1;
    }
    Some(SPECIFIC_OR_GET_INFO_SIZE)
}

pub fn decode_or_get_info_reply(buf: &[u8]) -> Option<OrGetInfoReply> {
    if buf.len() < SPECIFIC_OR_GET_INFO_SIZE {
        return None;
    }
    let lit = *buf.get(48)?;
    let dynflag = *buf.get(49)?;
    Some(OrGetInfoReply {
        index: u32_at(buf, 8)?,
        or_type: u32_at(buf, 12)?,
        protocol: u32_at(buf, 16)?,
        dcb_index: u32_at(buf, 36)?,
        vbios_address: u64_at(buf, 40)?,
        lit_by_vbios: lit != 0,
        disp_dynamic: dynflag != 0,
    })
}

/// `DFP_GET_INFO` request/reply (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DfpGetInfoReq {
    pub subdevice: u32,
    pub display_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DfpGetInfoReply {
    pub flags: u32,
    pub uhbr_supported: u32,
}

pub fn encode_dfp_get_info_req(req: &DfpGetInfoReq, out: &mut [u8]) -> Option<usize> {
    if out.len() < DFP_GET_INFO_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, req.subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, req.display_id) {
        return None;
    }
    if !write_u32_le(out, 8, 0) {
        return None;
    }
    if !write_u32_le(out, 12, 0) {
        return None;
    }
    Some(DFP_GET_INFO_SIZE)
}

pub fn decode_dfp_get_info_reply(buf: &[u8]) -> Option<DfpGetInfoReply> {
    if buf.len() < DFP_GET_INFO_SIZE {
        return None;
    }
    Some(DfpGetInfoReply {
        flags: u32_at(buf, 8)?,
        uhbr_supported: u32_at(buf, 12)?,
    })
}

/// `SYSTEM_GET_SCANLINE` reply fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanlineReply {
    pub scanline: u32,
    pub stereo_supported: bool,
    pub stereo_eye: u32,
}

pub fn encode_scanline_req(subdevice: u32, head: u32, out: &mut [u8]) -> Option<usize> {
    if out.len() < SYSTEM_GET_SCANLINE_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, head) {
        return None;
    }
    let mut i = 8;
    while i < SYSTEM_GET_SCANLINE_SIZE {
        if !write_u8(out, i, 0) {
            return None;
        }
        i += 1;
    }
    Some(SYSTEM_GET_SCANLINE_SIZE)
}

pub fn decode_scanline_reply(buf: &[u8]) -> Option<ScanlineReply> {
    if buf.len() < SYSTEM_GET_SCANLINE_SIZE {
        return None;
    }
    let sup = *buf.get(12)?;
    Some(ScanlineReply {
        scanline: u32_at(buf, 8)?,
        stereo_supported: sup != 0,
        stereo_eye: u32_at(buf, 16)?,
    })
}

/// `SYSTEM_GET_VBLANK_COUNTER` reply.
pub fn encode_vblank_req(subdevice: u32, head: u32, out: &mut [u8]) -> Option<usize> {
    if out.len() < SYSTEM_GET_VBLANK_COUNTER_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, head) {
        return None;
    }
    let mut i = 8;
    while i < SYSTEM_GET_VBLANK_COUNTER_SIZE {
        if !write_u8(out, i, 0) {
            return None;
        }
        i += 1;
    }
    Some(SYSTEM_GET_VBLANK_COUNTER_SIZE)
}

pub fn decode_vblank_reply(buf: &[u8]) -> Option<u32> {
    if buf.len() < SYSTEM_GET_VBLANK_COUNTER_SIZE {
        return None;
    }
    u32_at(buf, 12)
}

/// `GSYNC_GET_EXACT_PIXEL_CLOCK` encode/decode (24 bytes).
pub fn encode_pixel_clock_req(display_id: u32, out: &mut [u8]) -> Option<usize> {
    if out.len() < SYSTEM_GSYNC_PIXEL_CLOCK_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, display_id) {
        return None;
    }
    let mut i = 4;
    while i < SYSTEM_GSYNC_PIXEL_CLOCK_SIZE {
        if !write_u8(out, i, 0) {
            return None;
        }
        i += 1;
    }
    Some(SYSTEM_GSYNC_PIXEL_CLOCK_SIZE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelClockReply {
    pub numerator: u64,
    pub denominator: u64,
}

pub fn decode_pixel_clock_reply(buf: &[u8]) -> Option<PixelClockReply> {
    if buf.len() < SYSTEM_GSYNC_PIXEL_CLOCK_SIZE {
        return None;
    }
    Some(PixelClockReply {
        numerator: u64_at(buf, 8)?,
        denominator: u64_at(buf, 16)?,
    })
}

/// Pixel clock in kHz, saturating, 0 when unknown/denominator is zero.
pub fn pixel_clock_khz(num: u64, den: u64) -> u32 {
    if den == 0 || num == 0 {
        return 0;
    }
    let khz = num / den / 1000;
    if khz > u32::MAX as u64 {
        u32::MAX
    } else {
        khz as u32
    }
}

/// `SPECIFIC_GET_EDID_V2` 16-byte prefix encode.
pub fn encode_edid_prefix(
    subdevice: u32,
    display_id: u32,
    flags: u32,
    out: &mut [u8],
) -> Option<usize> {
    if out.len() < SPECIFIC_GET_EDID_PREFIX_SIZE {
        return None;
    }
    if !write_u32_le(out, 0, subdevice) {
        return None;
    }
    if !write_u32_le(out, 4, display_id) {
        return None;
    }
    if !write_u32_le(out, 8, 0) {
        return None;
    }
    if !write_u32_le(out, 12, flags) {
        return None;
    }
    Some(SPECIFIC_GET_EDID_PREFIX_SIZE)
}

/// Decode EDID `bufferSize` from a reply prefix (needs >= 16 bytes).
pub fn decode_edid_buffer_size(buf: &[u8]) -> Option<u32> {
    if buf.len() < SPECIFIC_GET_EDID_PREFIX_SIZE {
        return None;
    }
    u32_at(buf, 8)
}

/// Twelve-field RM-observed head evidence for klog (see REA doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvoHeadEvidence {
    pub head: u32,
    pub display_id: u32,
    pub active: u32,
    pub sor_index: u32,
    pub or_type: u32,
    pub protocol: u32,
    pub lane_count: u32,
    pub link_bw: u32,
    pub fec_enabled: u32,
    pub scanline: u32,
    pub vblank: u32,
    pub pixel_clock_khz: u32,
}

impl EvoHeadEvidence {
    pub const fn unknown(head: u32) -> Self {
        Self {
            head,
            display_id: 0,
            active: 0,
            sor_index: 0xffff_ffff,
            or_type: 0xffff_ffff,
            protocol: 0xffff_ffff,
            lane_count: 0,
            link_bw: 0,
            fec_enabled: 0,
            scanline: 0xffff_ffff,
            vblank: 0,
            pixel_clock_khz: 0,
        }
    }

    /// Stable `key=value` line, space separated, `display` in hex.
    /// Returns bytes written; truncates silently when `out` is short.
    pub fn to_klog(&self, out: &mut [u8]) -> usize {
        let mut pos = 0;
        pos = write_kv_u32(out, pos, "head=", self.head, false);
        pos = write_kv_u32(out, pos, "display=", self.display_id, true);
        pos = write_kv_u32(out, pos, "active=", self.active, false);
        pos = write_kv_u32(out, pos, "sor=", self.sor_index, false);
        pos = write_kv_u32(out, pos, "or_type=", self.or_type, false);
        pos = write_kv_u32(out, pos, "proto=", self.protocol, false);
        pos = write_kv_u32(out, pos, "lanes=", self.lane_count, false);
        pos = write_kv_u32(out, pos, "bw=", self.link_bw, false);
        pos = write_kv_u32(out, pos, "fec=", self.fec_enabled, false);
        pos = write_kv_u32(out, pos, "scan=", self.scanline, false);
        pos = write_kv_u32(out, pos, "vblank=", self.vblank, false);
        pos = write_kv_u32_no_sp(out, pos, "pclk_khz=", self.pixel_clock_khz, false);
        pos
    }
}

fn push_byte(out: &mut [u8], pos: usize, b: u8) -> usize {
    if let Some(slot) = out.get_mut(pos) {
        *slot = b;
        pos + 1
    } else {
        pos
    }
}

fn push_str(out: &mut [u8], mut pos: usize, s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(b) = bytes.get(i) {
            let next = match pos.checked_add(1) {
                Some(n) => n,
                None => break,
            };
            if out.get(next - 1).is_none() {
                break;
            }
            pos = push_byte(out, pos, *b);
        }
        i += 1;
    }
    pos
}

fn push_u32(out: &mut [u8], mut pos: usize, v: u32, hex: bool) -> usize {
    if hex {
        pos = push_str(out, pos, "0x");
        let mut started = false;
        let mut shift = 28;
        loop {
            let nibble = ((v >> shift) & 0xf) as u8;
            if nibble != 0 || started || shift == 0 {
                started = true;
                let c = if nibble < 10 {
                    b'0' + nibble
                } else {
                    b'a' + (nibble - 10)
                };
                pos = push_byte(out, pos, c);
            }
            if shift == 0 {
                break;
            }
            shift -= 4;
        }
        return pos;
    }
    if v == 0 {
        return push_byte(out, pos, b'0');
    }
    let mut div = 1_000_000_000u32;
    let mut started = false;
    while div > 0 {
        let digit = v / div;
        if digit != 0 || started || div == 1 {
            started = true;
            pos = push_byte(out, pos, b'0' + (digit % 10) as u8);
        }
        let remainder = v % div;
        div /= 10;
        if div == 0 {
            break;
        }
        let _ = remainder;
    }
    pos
}

fn write_kv_u32(out: &mut [u8], pos: usize, key: &str, v: u32, hex: bool) -> usize {
    let pos = push_str(out, pos, key);
    let pos = push_u32(out, pos, v, hex);
    push_byte(out, pos, b' ')
}

fn write_kv_u32_no_sp(out: &mut [u8], pos: usize, key: &str, v: u32, hex: bool) -> usize {
    let pos = push_str(out, pos, key);
    push_u32(out, pos, v, hex)
}

#[allow(dead_code)]
fn encode_u64_into(out: &mut [u8], off: usize, v: u64) -> bool {
    write_u64_le(out, off, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn num_heads_reply_decodes_count() {
        let mut buf = [0u8; SYSTEM_GET_NUM_HEADS_SIZE];
        write_u32_le(&mut buf, 8, 4);
        assert_eq!(decode_num_heads_reply(&buf), Some(4));
        assert_eq!(decode_num_heads_reply(&buf[..11]), None);
    }

    #[test]
    fn system_get_active_round_trip() {
        let req = SystemGetActiveReq {
            subdevice: 0,
            head: 1,
            flags: 0,
        };
        let mut buf = [0u8; SYSTEM_GET_ACTIVE_SIZE];
        assert_eq!(encode_system_get_active(&req, &mut buf), Some(20));
        assert_eq!(u32_at(&buf, 0), Some(0));
        assert_eq!(u32_at(&buf, 4), Some(1));
        // Canned reply: displayId 0x11, stale SOR 2.
        let mut reply = [0u8; SYSTEM_GET_ACTIVE_SIZE];
        write_u32_le(&mut reply, 12, 0x11);
        write_u32_le(&mut reply, 16, 2);
        let decoded = decode_system_get_active_reply(&reply).unwrap();
        assert_eq!(decoded.display_id, 0x11);
        assert_eq!(decoded.stale_sor_index, 2);
        // Short buffer fails closed.
        assert_eq!(decode_system_get_active_reply(&reply[..10]), None);
        assert_eq!(encode_system_get_active(&req, &mut buf[..10]), None);
    }

    #[test]
    fn system_get_active_variant_layouts() {
        assert_eq!(SYSTEM_GET_ACTIVE_SIZE_R570, 16);
        assert_eq!(SYSTEM_GET_ACTIVE_SIZE_R620, 20);
        assert_eq!(SYSTEM_GET_ACTIVE_SIZE, 20);
        assert_eq!(GetActiveWireFormat::R570.size(), 16);
        assert_eq!(GetActiveWireFormat::R620.size(), 20);
        assert!(!GetActiveWireFormat::R570.has_stale_sor());
        assert!(GetActiveWireFormat::R620.has_stale_sor());

        let req = SystemGetActiveReq {
            subdevice: 0,
            head: 3,
            flags: 0,
        };
        let mut b16 = [0u8; 16];
        assert_eq!(
            encode_system_get_active_variant(&req, GetActiveWireFormat::R570, &mut b16),
            Some(16)
        );
        assert_eq!(u32_at(&b16, 4), Some(3));
        let mut short = [0u8; 15];
        assert_eq!(
            encode_system_get_active_variant(&req, GetActiveWireFormat::R570, &mut short),
            None
        );

        let mut b20 = [0u8; 20];
        assert_eq!(
            encode_system_get_active_variant(&req, GetActiveWireFormat::R620, &mut b20),
            Some(20)
        );
        assert_eq!(u32_at(&b20, 16), Some(0));
    }

    #[test]
    fn system_get_active_probe_records_size_and_status() {
        // R570 16-byte reply: displayId at 12, no stale field.
        let mut reply16 = [0u8; 16];
        write_u32_le(&mut reply16, 12, 0x800);
        let p16 = decode_system_get_active_probe(GetActiveWireFormat::R570, 2, 0, &reply16);
        assert_eq!(p16.reply_len, 16);
        assert!(p16.decoded);
        assert_eq!(p16.display_id, 0x800);
        assert_eq!(p16.stale_sor_index, 0);
        let w = p16.klog_words();
        assert_eq!(w[0] >> 56, 0); // R570
        assert_eq!((w[0] >> 48) & 0xff, 2); // head
        assert_eq!((w[0] >> 32) & 0xffff, 16); // reply length
        assert_eq!(w[0] & 0xffff_ffff, 0); // status
        assert_eq!(w[1], 0x800);
        assert_eq!(w[3] & 0xff, 1); // decoded
        assert_eq!((w[3] >> 8) & 0xff, 16); // expected size

        // R620 20-byte reply: stale SOR at 16.
        let mut reply20 = [0u8; 20];
        write_u32_le(&mut reply20, 12, 0x800);
        write_u32_le(&mut reply20, 16, 3);
        let p20 = decode_system_get_active_probe(GetActiveWireFormat::R620, 0, 0x1f, &reply20);
        assert_eq!(p20.reply_len, 20);
        assert!(p20.decoded);
        assert_eq!(p20.status, 0x1f);
        assert_eq!(p20.stale_sor_index, 3);
        assert_eq!(p20.klog_words()[0] >> 56, 1); // R620

        // A short reply records the status and the short length, no guess.
        let p_short =
            decode_system_get_active_probe(GetActiveWireFormat::R570, 1, 0x1f, &reply16[..15]);
        assert!(!p_short.decoded);
        assert_eq!(p_short.reply_len, 15);
        assert_eq!(p_short.status, 0x1f);
        assert_eq!(p_short.display_id, 0);
        assert_eq!(p_short.stale_sor_index, 0);
    }

    #[test]
    fn supported_and_connect_state_round_trip() {
        let mut buf = [0u8; SYSTEM_GET_SUPPORTED_SIZE];
        assert_eq!(encode_system_get_supported(0, &mut buf), Some(12));
        write_u32_le(&mut buf, 4, 0x110);
        write_u32_le(&mut buf, 8, 0x100);
        let sup = decode_system_get_supported_reply(&buf).unwrap();
        assert_eq!(sup.display_mask, 0x110);
        assert_eq!(sup.display_mask_ddc, 0x100);
        assert_eq!(encode_system_get_supported(0, &mut buf[..8]), None);

        let mut conn = [0u8; SYSTEM_GET_CONNECT_STATE_SIZE];
        assert_eq!(
            encode_connect_state(0, CONNECT_STATE_FLAGS_CACHED_NO_DDC, 0x110, &mut conn),
            Some(16)
        );
        assert_eq!(u32_at(&conn, 4), Some(0x31));
        assert_eq!(u32_at(&conn, 8), Some(0x110));
        write_u32_le(&mut conn, 8, 0x100);
        write_u32_le(&mut conn, 12, 25);
        let decoded = decode_connect_state_reply(&conn).unwrap();
        assert_eq!(decoded.display_mask, 0x100);
        assert_eq!(decoded.retry_time_ms, 25);

        let mut kind = [0u8; SPECIFIC_GET_TYPE_SIZE];
        assert_eq!(encode_specific_get_type(0, 0x100, &mut kind), Some(12));
        write_u32_le(&mut kind, 8, 2);
        assert_eq!(decode_specific_get_type_reply(&kind), Some(2));
    }

    #[test]
    fn connector_data_round_trip_and_bad_count() {
        let req = ConnectorDataReq {
            subdevice: 0,
            display_id: 0x11,
        };
        let mut buf = [0u8; SPECIFIC_CONNECTOR_DATA_SIZE];
        assert_eq!(encode_connector_data_req(&req, &mut buf), Some(72));
        let mut reply = [0u8; SPECIFIC_CONNECTOR_DATA_SIZE];
        write_u32_le(&mut reply, 8, 1);
        write_u32_le(&mut reply, 12, 0x11);
        write_u32_le(&mut reply, 16, 2);
        write_u32_le(&mut reply, 20, 3);
        write_u32_le(&mut reply, 24, 7);
        write_u32_le(&mut reply, 28, 1);
        write_u32_le(&mut reply, 32, 4);
        write_u32_le(&mut reply, 36, 8);
        write_u32_le(&mut reply, 40, 0);
        write_u32_le(&mut reply, 68, 1);
        let decoded = decode_connector_data_reply(&reply).unwrap();
        assert_eq!(decoded.count, 2);
        assert_eq!(decoded.entries[0].index, 3);
        assert_eq!(decoded.entries[1].conn_type, 8);
        assert_eq!(decoded.platform, 1);
        // count > 4 is rejected, never panics.
        let mut bad = [0u8; SPECIFIC_CONNECTOR_DATA_SIZE];
        write_u32_le(&mut bad, 16, 5);
        assert_eq!(
            decode_connector_data_reply(&bad),
            Err(ReadbackError::BadCount)
        );
        assert_eq!(
            decode_connector_data_reply(&bad[..20]),
            Err(ReadbackError::ShortBuffer)
        );
    }

    #[test]
    fn write_u64_le_and_connector_entries_fail_closed() {
        // [V] Short/overflowing u64 stores report false and leave the buffer intact.
        let mut short = [0xaau8; 7];
        assert!(!write_u64_le(&mut short, 0, 1));
        assert_eq!(short, [0xaau8; 7]);
        assert!(!write_u64_le(&mut [0u8; 16], usize::MAX, 1));
        let mut buf = [0u8; 16];
        assert!(write_u64_le(&mut buf, 8, 0x0102_0304_0506_0708));
        assert_eq!(&buf[8..], &0x0102_0304_0506_0708u64.to_le_bytes());

        // [V] Connector entries decode in order; an over-max count is BadCount.
        let mut reply = [0u8; SPECIFIC_CONNECTOR_DATA_SIZE];
        write_u32_le(&mut reply, 16, 2);
        write_u32_le(&mut reply, 20, 7);
        write_u32_le(&mut reply, 24, 6);
        write_u32_le(&mut reply, 28, 1);
        write_u32_le(&mut reply, 32, 9);
        write_u32_le(&mut reply, 36, 2);
        write_u32_le(&mut reply, 40, 3);
        let decoded = decode_connector_data_reply(&reply).unwrap();
        assert_eq!(decoded.count, 2);
        assert_eq!(
            decoded.entries[0],
            ConnectorEntry {
                index: 7,
                conn_type: 6,
                location: 1,
            }
        );
        assert_eq!(decoded.entries[1].index, 9);
        write_u32_le(&mut reply, 16, (NV0073_CTRL_MAX_CONNECTORS + 1) as u32);
        assert_eq!(
            decode_connector_data_reply(&reply),
            Err(ReadbackError::BadCount)
        );
    }

    #[test]
    fn dp_link_config_round_trip() {
        let req = DpLinkConfigReq {
            subdevice: 0,
            display_id: 0x11,
        };
        let mut buf = [0u8; DP_GET_LINK_CONFIG_SIZE];
        assert_eq!(encode_dp_link_config_req(&req, &mut buf), Some(24));
        let mut reply = [0u8; DP_GET_LINK_CONFIG_SIZE];
        write_u32_le(&mut reply, 8, 4);
        write_u32_le(&mut reply, 12, 0x1e);
        write_u32_le(&mut reply, 16, 0);
        reply[20] = 1;
        let decoded = decode_dp_link_config_reply(&reply).unwrap();
        assert_eq!(decoded.lane_count, 4);
        assert_eq!(decoded.link_bw, 0x1e);
        assert!(decoded.fec_enabled);
        assert_eq!(decode_dp_link_config_reply(&reply[..10]), None);
    }

    #[test]
    fn or_get_info_round_trip() {
        let req = OrGetInfoReq {
            subdevice: 0,
            display_id: 0x11,
        };
        let mut buf = [0u8; SPECIFIC_OR_GET_INFO_SIZE];
        assert_eq!(encode_or_get_info_req(&req, &mut buf), Some(56));
        let mut reply = [0u8; SPECIFIC_OR_GET_INFO_SIZE];
        write_u32_le(&mut reply, 8, 2);
        write_u32_le(&mut reply, 12, 2);
        write_u32_le(&mut reply, 16, 8);
        write_u32_le(&mut reply, 36, 5);
        write_u64_le(&mut reply, 40, 0x1234_5678);
        reply[48] = 1;
        let decoded = decode_or_get_info_reply(&reply).unwrap();
        assert_eq!(decoded.index, 2);
        assert_eq!(decoded.or_type, 2);
        assert_eq!(decoded.protocol, 8);
        assert_eq!(decoded.dcb_index, 5);
        assert_eq!(decoded.vbios_address, 0x1234_5678);
        assert_eq!(decode_or_get_info_reply(&reply[..10]), None);
    }

    #[test]
    fn dfp_scanline_vblank_pixel_edid_prefix() {
        let mut buf = [0u8; DFP_GET_INFO_SIZE];
        let req = DfpGetInfoReq {
            subdevice: 0,
            display_id: 0x11,
        };
        assert_eq!(encode_dfp_get_info_req(&req, &mut buf), Some(16));
        write_u32_le(&mut buf, 8, 0x0000_0308);
        let decoded = decode_dfp_get_info_reply(&buf).unwrap();
        assert_eq!(decoded.flags & 0x7, 0);

        let mut scan = [0u8; SYSTEM_GET_SCANLINE_SIZE];
        assert_eq!(encode_scanline_req(0, 1, &mut scan), Some(20));
        write_u32_le(&mut scan, 8, 1125);
        let s = decode_scanline_reply(&scan).unwrap();
        assert_eq!(s.scanline, 1125);

        let mut vb = [0u8; SYSTEM_GET_VBLANK_COUNTER_SIZE];
        assert_eq!(encode_vblank_req(0, 0, &mut vb), Some(16));
        write_u32_le(&mut vb, 12, 42);
        assert_eq!(decode_vblank_reply(&vb), Some(42));
        assert_eq!(decode_vblank_reply(&vb[..8]), None);

        let mut pc = [0u8; SYSTEM_GSYNC_PIXEL_CLOCK_SIZE];
        assert_eq!(encode_pixel_clock_req(0x11, &mut pc), Some(24));
        write_u64_le(&mut pc, 8, 594_000_000);
        write_u64_le(&mut pc, 16, 1);
        let p = decode_pixel_clock_reply(&pc).unwrap();
        assert_eq!(pixel_clock_khz(p.numerator, p.denominator), 594_000);
        assert_eq!(pixel_clock_khz(1, 0), 0);

        let mut edid = [0u8; SPECIFIC_GET_EDID_PREFIX_SIZE];
        assert_eq!(encode_edid_prefix(0, 0x11, 1, &mut edid), Some(16));
        write_u32_le(&mut edid, 8, 128);
        assert_eq!(decode_edid_buffer_size(&edid), Some(128));
        assert_eq!(decode_edid_buffer_size(&edid[..8]), None);
    }

    #[test]
    fn klog_is_stable_and_truncates_safely() {
        let ev = EvoHeadEvidence {
            head: 0,
            display_id: 0x11,
            active: 1,
            sor_index: 2,
            or_type: 2,
            protocol: 8,
            lane_count: 4,
            link_bw: 0x1e,
            fec_enabled: 0,
            scanline: 1125,
            vblank: 42,
            pixel_clock_khz: 594_000,
        };
        let mut out = [0u8; 256];
        let n = ev.to_klog(&mut out);
        let s = core::str::from_utf8(&out[..n]).unwrap();
        assert!(s.contains("head=0"));
        assert!(s.contains("display=0x11"));
        assert!(s.contains("lanes=4"));
        // Tiny buffer truncates without panic.
        let mut small = [0u8; 8];
        let m = ev.to_klog(&mut small);
        assert!(m <= 8);
    }

    #[test]
    fn all_sizes_match_header_layouts() {
        assert_eq!(SYSTEM_GET_ACTIVE_SIZE, 20);
        assert_eq!(SYSTEM_GET_ACTIVE_SIZE_R620, 20);
        assert_eq!(SYSTEM_GET_ACTIVE_SIZE_R570, 16);
        assert_eq!(SPECIFIC_CONNECTOR_DATA_SIZE, 72);
        assert_eq!(DP_GET_LINK_CONFIG_SIZE, 24);
        assert_eq!(SPECIFIC_OR_GET_INFO_SIZE, 56);
        assert_eq!(DFP_GET_INFO_SIZE, 16);
        assert_eq!(SYSTEM_CONNECTOR_TABLE_SIZE, 268);
    }
}
