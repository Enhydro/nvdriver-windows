//! NV0073 display RM-control wire codecs (clean-room, open headers only).
//!
//! Byte-exact LE encoders/decoders for the read-only display-observation
//! controls and the DP link-training controls on the `NV04_DISPLAY_COMMON`
//! (`0x0073`) object. Every `SIZE` and field offset below matches the
//! open-source headers, verified by compiling them with gcc and printing
//! `sizeof`/`offsetof` (see `docs/RM_DISPLAY_CTRL.md` for the table):
//! - `NV0073_CTRL_SYSTEM_GET_ACTIVE_PARAMS` (`ctrl0073system.h:664`)
//! - `NV0073_CTRL_SPECIFIC_OR_GET_INFO_PARAMS` (`ctrl0073specific.h:2039`)
//! - `NV0073_CTRL_SPECIFIC_GET_CONNECTOR_DATA_PARAMS`
//!   (`ctrl0073specific.h:399`)
//! - `NV0073_CTRL_DFP_GET_INFO_PARAMS` (`ctrl0073dfp.h:127`)
//! - `NV0073_CTRL_DP_GET_LINK_CONFIG_PARAMS` (`ctrl0073dp.h:1323`)
//! - `NV0073_CTRL_DP_CTRL_PARAMS` (`ctrl0073dp.h:445`)
//! - `NV0073_CTRL_DP_AUXCH_CTRL_PARAMS` (`ctrl0073dp.h:156`)
//! - `NV0073_CTRL_CMD_DP_GET_CAPS_PARAMS` (`ctrl0073dp.h:1724`)
//! - `NV0073_CTRL_CMD_DSC_CAP_PARAMS` (`ctrl0073common.h:62`)
//!
//! `NvBool` is one byte (`nvtypes.h`); C natural packing applies (tight
//! `u8` runs, `NvU64` at 8-byte alignment, tail padded to 4 or 8).
//! Decoders are total: any short/truncated/over-long input yields
//! `Err(WireError::Length)` — never a panic, never an out-of-bounds read.

use super::le::{bytes_at, u32_at, u64_at, u8_at};
use super::{check, checked_read, Wire, WireError};

fn put_u8(out: &mut [u8], off: usize, v: u8, size: usize) -> Result<(), WireError> {
    match out.get_mut(off) {
        Some(s) => {
            *s = v;
            Ok(())
        }
        None => Err(WireError::Length {
            expected: size,
            actual: out.len(),
        }),
    }
}

fn put_u32(out: &mut [u8], off: usize, v: u32, size: usize) -> Result<(), WireError> {
    let end = off.saturating_add(4);
    match out.get_mut(off..end) {
        Some(s) => {
            let b = v.to_le_bytes();
            s[0] = b[0];
            s[1] = b[1];
            s[2] = b[2];
            s[3] = b[3];
            Ok(())
        }
        None => Err(WireError::Length {
            expected: size,
            actual: out.len(),
        }),
    }
}

fn put_u64(out: &mut [u8], off: usize, v: u64, size: usize) -> Result<(), WireError> {
    let end = off.saturating_add(8);
    match out.get_mut(off..end) {
        Some(s) => {
            let b = v.to_le_bytes();
            let mut i = 0;
            while i < 8 {
                match (s.get_mut(i), b.get(i)) {
                    (Some(dst), Some(&src)) => *dst = src,
                    _ => {
                        return Err(WireError::Length {
                            expected: size,
                            actual: out.len(),
                        })
                    }
                }
                i += 1;
            }
            Ok(())
        }
        None => Err(WireError::Length {
            expected: size,
            actual: out.len(),
        }),
    }
}

fn put_bytes<const N: usize>(
    out: &mut [u8],
    off: usize,
    v: &[u8; N],
    size: usize,
) -> Result<(), WireError> {
    let end = off.saturating_add(N);
    match out.get_mut(off..end) {
        Some(slot) => {
            let mut i = 0;
            while i < N {
                match (slot.get_mut(i), v.get(i)) {
                    (Some(dst), Some(&src)) => *dst = src,
                    _ => {
                        return Err(WireError::Length {
                            expected: size,
                            actual: out.len(),
                        })
                    }
                }
                i += 1;
            }
            Ok(())
        }
        None => Err(WireError::Length {
            expected: size,
            actual: out.len(),
        }),
    }
}

/// `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE (0x73010c)` (`ctrl0073system.h:660`).
/// In: `subDeviceInstance`, `head`, `flags`; out: `displayId`,
/// `staleSorIndex`. 20 bytes.
pub const NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE: u32 = 0x73010c;
/// `CLIENT` flag bit 0 (`ctrl0073system.h:673`): `0` = any display incl.
/// boot-established, `1` = NV-client established only.
pub const NV0073_CTRL_SYSTEM_GET_ACTIVE_FLAGS_CLIENT: u32 = 0x1;
/// `GOP_STALE_HEAD_NEEDS_CLEANUP` output bit 1 (`ctrl0073system.h:676`).
pub const NV0073_CTRL_SYSTEM_GET_ACTIVE_FLAGS_GOP_STALE: u32 = 0x2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemGetActive {
    pub subdevice: u32,
    pub head: u32,
    pub flags: u32,
    pub display_id: u32,
    pub stale_sor: u32,
}

impl Wire for SystemGetActive {
    const SIZE: usize = 20;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            head: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            flags: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
            stale_sor: checked_read(u32_at(bytes, 16), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.head, Self::SIZE)?;
        put_u32(bytes, 8, self.flags, Self::SIZE)?;
        put_u32(bytes, 12, self.display_id, Self::SIZE)?;
        put_u32(bytes, 16, self.stale_sor, Self::SIZE)?;
        Ok(())
    }
}

/// `SYSTEM_GET_ACTIVE` classification: READ-ONLY query (gate-1
/// eligible, `docs/GATE1_RM_CONTROL_AUDIT.md` row `0x73010c`). It
/// returns the active displayId for a head and mutates nothing.
pub const NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE_IS_READ_ONLY: bool = true;

/// R570-generation `GET_ACTIVE` params (16 B): the same command
/// `0x73010c` without the 620.85 `staleSorIndex` tail field
/// (nouveau `r570/nvrm/disp.h:213-219`). The leading explanation for
/// the guest `0x1f` (`NV_ERR_INVALID_ARGUMENT`) is the size mismatch
/// (20 B sent to an R570 RM expecting 16 B) — see
/// `docs/GET_ACTIVE_0X1F_ANALYSIS.md` hypothesis H1. Additive codec
/// for the read-only discriminator probe; the 20 B codec above
/// remains the 620.85 form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemGetActive16 {
    pub subdevice: u32,
    pub head: u32,
    pub flags: u32,
    pub display_id: u32,
}

impl Wire for SystemGetActive16 {
    const SIZE: usize = 16;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            head: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            flags: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.head, Self::SIZE)?;
        put_u32(bytes, 8, self.flags, Self::SIZE)?;
        put_u32(bytes, 12, self.display_id, Self::SIZE)?;
        Ok(())
    }
}

/// Either generation of `GET_ACTIVE` reply, by length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GetActiveReply {
    /// R570 16 B form (no staleSorIndex).
    V16(SystemGetActive16),
    /// 620.85 20 B form.
    V20(SystemGetActive),
}

/// Decode a `GET_ACTIVE` reply of either generation (16 or 20 B);
/// any other length is `WireError::Length`.
pub fn decode_get_active_reply(bytes: &[u8]) -> Result<GetActiveReply, WireError> {
    match bytes.len() {
        SystemGetActive16::SIZE => Ok(GetActiveReply::V16(SystemGetActive16::decode(bytes)?)),
        SystemGetActive::SIZE => Ok(GetActiveReply::V20(SystemGetActive::decode(bytes)?)),
        other => Err(WireError::Length {
            expected: SystemGetActive16::SIZE,
            actual: other,
        }),
    }
}

/// `NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO (0x73028b)`
/// (`ctrl0073specific.h:2035`). 56 bytes; `vbiosAddress` is 8-aligned.
pub const NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO: u32 = 0x73028b;
/// OR type SOR (`ctrl0073specific.h:2058`).
pub const NV0073_CTRL_SPECIFIC_OR_TYPE_SOR: u32 = 0x2;
/// SOR protocol DP-A (`ctrl0073specific.h:2074`).
pub const NV0073_CTRL_SPECIFIC_OR_PROTOCOL_DP_A: u32 = 0x8;
/// SOR protocol single-TMDS-A (`ctrl0073specific.h:2071`).
pub const NV0073_CTRL_SPECIFIC_OR_PROTOCOL_TMDS_A: u32 = 0x1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecificOrGetInfo {
    pub subdevice: u32,
    pub display_id: u32,
    pub index: u32,
    pub or_type: u32,
    pub protocol: u32,
    pub dither_type: u32,
    pub dither_algo: u32,
    pub location: u32,
    pub root_port_id: u32,
    pub dcb_index: u32,
    pub vbios_address: u64,
    pub lit_by_vbios: bool,
    pub disp_dynamic: bool,
}

impl Wire for SpecificOrGetInfo {
    const SIZE: usize = 56;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            index: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            or_type: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
            protocol: checked_read(u32_at(bytes, 16), bytes, Self::SIZE)?,
            dither_type: checked_read(u32_at(bytes, 20), bytes, Self::SIZE)?,
            dither_algo: checked_read(u32_at(bytes, 24), bytes, Self::SIZE)?,
            location: checked_read(u32_at(bytes, 28), bytes, Self::SIZE)?,
            root_port_id: checked_read(u32_at(bytes, 32), bytes, Self::SIZE)?,
            dcb_index: checked_read(u32_at(bytes, 36), bytes, Self::SIZE)?,
            vbios_address: checked_read(u64_at(bytes, 40), bytes, Self::SIZE)?,
            lit_by_vbios: checked_read(u8_at(bytes, 48), bytes, Self::SIZE)? != 0,
            disp_dynamic: checked_read(u8_at(bytes, 49), bytes, Self::SIZE)? != 0,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.display_id, Self::SIZE)?;
        put_u32(bytes, 8, self.index, Self::SIZE)?;
        put_u32(bytes, 12, self.or_type, Self::SIZE)?;
        put_u32(bytes, 16, self.protocol, Self::SIZE)?;
        put_u32(bytes, 20, self.dither_type, Self::SIZE)?;
        put_u32(bytes, 24, self.dither_algo, Self::SIZE)?;
        put_u32(bytes, 28, self.location, Self::SIZE)?;
        put_u32(bytes, 32, self.root_port_id, Self::SIZE)?;
        put_u32(bytes, 36, self.dcb_index, Self::SIZE)?;
        put_u64(bytes, 40, self.vbios_address, Self::SIZE)?;
        put_u8(bytes, 48, u8::from(self.lit_by_vbios), Self::SIZE)?;
        put_u8(bytes, 49, u8::from(self.disp_dynamic), Self::SIZE)?;
        Ok(())
    }
}

/// One connector-table entry: `{index, type, location}`, 12 bytes
/// (`ctrl0073specific.h:405-409`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectorEntry {
    pub index: u32,
    pub conn_type: u32,
    pub location: u32,
}

impl ConnectorEntry {
    pub const SIZE: usize = 12;

    pub fn decode(bytes: &[u8], off: usize) -> Result<Self, WireError> {
        let end = off.saturating_add(Self::SIZE);
        let actual = bytes.len().saturating_sub(off.min(bytes.len()));
        let slice = bytes.get(off..end).ok_or(WireError::Length {
            expected: Self::SIZE,
            actual,
        })?;
        Ok(Self {
            index: checked_read(u32_at(slice, 0), bytes, Self::SIZE)?,
            conn_type: checked_read(u32_at(slice, 4), bytes, Self::SIZE)?,
            location: checked_read(u32_at(slice, 8), bytes, Self::SIZE)?,
        })
    }

    pub fn encode(&self, bytes: &mut [u8], off: usize) -> Result<(), WireError> {
        let end = off.saturating_add(Self::SIZE);
        let actual = bytes.len().saturating_sub(off.min(bytes.len()));
        let slice = bytes.get_mut(off..end).ok_or(WireError::Length {
            expected: Self::SIZE,
            actual,
        })?;
        put_u32(slice, 0, self.index, Self::SIZE)?;
        put_u32(slice, 4, self.conn_type, Self::SIZE)?;
        put_u32(slice, 8, self.location, Self::SIZE)?;
        Ok(())
    }
}

/// Max connector entries (`NV0073_CTRL_MAX_CONNECTORS`,
/// `ctrl0073specific.h:395`).
pub const NV0073_CTRL_MAX_CONNECTORS: usize = 4;
/// Connector-present flag bit (`ctrl0073specific.h:414-416`).
pub const NV0073_CTRL_SPECIFIC_CONNECTOR_DATA_FLAGS_PRESENT: u32 = 0x1;

/// `NV0073_CTRL_CMD_SPECIFIC_GET_CONNECTOR_DATA (0x730250)`
/// (`ctrl0073specific.h:392`). 72 bytes: header, `count`, 4 x 12-byte
/// entries at offset 20, `platform` at 68.
pub const NV0073_CTRL_CMD_SPECIFIC_GET_CONNECTOR_DATA: u32 = 0x730250;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecificGetConnectorData {
    pub subdevice: u32,
    pub display_id: u32,
    pub flags: u32,
    pub ddc_partners: u32,
    pub count: u32,
    pub entries: [ConnectorEntry; NV0073_CTRL_MAX_CONNECTORS],
    pub platform: u32,
}

impl Wire for SpecificGetConnectorData {
    const SIZE: usize = 72;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let count = checked_read(u32_at(bytes, 16), bytes, Self::SIZE)?;
        if count as usize > NV0073_CTRL_MAX_CONNECTORS {
            return Err(WireError::Length {
                expected: NV0073_CTRL_MAX_CONNECTORS,
                actual: count as usize,
            });
        }
        let mut entries = [ConnectorEntry {
            index: 0,
            conn_type: 0,
            location: 0,
        }; NV0073_CTRL_MAX_CONNECTORS];
        let mut i = 0;
        while i < NV0073_CTRL_MAX_CONNECTORS {
            match entries.get_mut(i) {
                Some(slot) => *slot = ConnectorEntry::decode(bytes, 20 + i * 12)?,
                None => {
                    return Err(WireError::Length {
                        expected: NV0073_CTRL_MAX_CONNECTORS,
                        actual: i,
                    })
                }
            }
            i += 1;
        }
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            flags: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            ddc_partners: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
            count,
            entries,
            platform: checked_read(u32_at(bytes, 68), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        if self.count as usize > NV0073_CTRL_MAX_CONNECTORS {
            return Err(WireError::Length {
                expected: NV0073_CTRL_MAX_CONNECTORS,
                actual: self.count as usize,
            });
        }
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.display_id, Self::SIZE)?;
        put_u32(bytes, 8, self.flags, Self::SIZE)?;
        put_u32(bytes, 12, self.ddc_partners, Self::SIZE)?;
        put_u32(bytes, 16, self.count, Self::SIZE)?;
        let mut i = 0;
        while i < NV0073_CTRL_MAX_CONNECTORS {
            match self.entries.get(i) {
                Some(e) => e.encode(bytes, 20 + i * 12)?,
                None => {
                    return Err(WireError::Length {
                        expected: NV0073_CTRL_MAX_CONNECTORS,
                        actual: i,
                    })
                }
            }
            i += 1;
        }
        put_u32(bytes, 68, self.platform, Self::SIZE)?;
        Ok(())
    }
}

/// `NV0073_CTRL_CMD_DFP_GET_INFO (0x731140)` (`ctrl0073dfp.h:123`).
/// 16 bytes: sub, display, flags, UHBR mask.
pub const NV0073_CTRL_CMD_DFP_GET_INFO: u32 = 0x731140;
/// DFP signal-type DisplayPort (`flags` bits 2:0 == 3; `ctrl0073dfp.h`
/// DFP signal field).
pub const NV0073_CTRL_DFP_SIGNAL_DP: u32 = 0x3;
/// HDMI-capable flag bit 8.
pub const NV0073_CTRL_DFP_FLAGS_HDMI_CAPABLE: u32 = 0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DfpGetInfo {
    pub subdevice: u32,
    pub display_id: u32,
    pub flags: u32,
    pub uhbr_supported: u32,
}

impl Wire for DfpGetInfo {
    const SIZE: usize = 16;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            flags: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            uhbr_supported: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.display_id, Self::SIZE)?;
        put_u32(bytes, 8, self.flags, Self::SIZE)?;
        put_u32(bytes, 12, self.uhbr_supported, Self::SIZE)?;
        Ok(())
    }
}

/// `NV0073_CTRL_CMD_DP_GET_LINK_CONFIG (0x731360)` (`ctrl0073dp.h:1319`).
/// 24 bytes. `link_bw` and `dp2_link_bw` are mutually exclusive (one is
/// zero); `bFECEnabled` is a single `NvBool` at offset 20.
pub const NV0073_CTRL_CMD_DP_GET_LINK_CONFIG: u32 = 0x731360;
/// Lane-count codes, low 4 bits (`ctrl0073dp.h:1332-1336`).
pub const NV0073_CTRL_DP_LANE_COUNT_1: u32 = 0x1;
pub const NV0073_CTRL_DP_LANE_COUNT_2: u32 = 0x2;
pub const NV0073_CTRL_DP_LANE_COUNT_4: u32 = 0x4;
/// Link-BW codes (`ctrl0073dp.h:1337-1341` and neighbours).
pub const NV0073_CTRL_DP_LINK_BW_RBR: u32 = 0x06;
pub const NV0073_CTRL_DP_LINK_BW_HBR: u32 = 0x0a;
pub const NV0073_CTRL_DP_LINK_BW_HBR2: u32 = 0x14;
pub const NV0073_CTRL_DP_LINK_BW_HBR3: u32 = 0x1e;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpGetLinkConfig {
    pub subdevice: u32,
    pub display_id: u32,
    pub lane_count: u32,
    pub link_bw: u32,
    pub dp2_link_bw: u32,
    pub fec_enabled: bool,
}

impl Wire for DpGetLinkConfig {
    const SIZE: usize = 24;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            lane_count: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            link_bw: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
            dp2_link_bw: checked_read(u32_at(bytes, 16), bytes, Self::SIZE)?,
            fec_enabled: checked_read(u8_at(bytes, 20), bytes, Self::SIZE)? != 0,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.display_id, Self::SIZE)?;
        put_u32(bytes, 8, self.lane_count, Self::SIZE)?;
        put_u32(bytes, 12, self.link_bw, Self::SIZE)?;
        put_u32(bytes, 16, self.dp2_link_bw, Self::SIZE)?;
        put_u8(bytes, 20, u8::from(self.fec_enabled), Self::SIZE)?;
        Ok(())
    }
}

/// `NV0073_CTRL_CMD_DP_CTRL (0x731343)` (`ctrl0073dp.h:441`). 28 bytes.
/// Assumes link training already occurred; `err`/`retryTimeMs` are outputs.
pub const NV0073_CTRL_CMD_DP_CTRL: u32 = 0x731343;
/// `cmd` word bits (`ctrl0073dp.h:455-501`).
pub const NV0073_CTRL_DP_CMD_SET_LANE_COUNT: u32 = 1 << 0;
pub const NV0073_CTRL_DP_CMD_SET_LINK_BW: u32 = 1 << 1;
pub const NV0073_CTRL_DP_CMD_DISABLE_DOWNSPREAD: u32 = 1 << 2;
pub const NV0073_CTRL_DP_CMD_SET_FORMAT_MODE_MST: u32 = 1 << 4;
pub const NV0073_CTRL_DP_CMD_FAST_LINK_TRAINING: u32 = 1 << 5;
pub const NV0073_CTRL_DP_CMD_ENABLE_FEC: u32 = 1 << 15;
/// `data` lane-count field, bits 4:0 (`ctrl0073dp.h:513-518`).
pub const NV0073_CTRL_DP_DATA_LANE_COUNT_MASK: u32 = 0x1f;
/// `data` link-BW field, bits 15:8 (`ctrl0073dp.h:519-524`).
pub const NV0073_CTRL_DP_DATA_LINK_BW_SHIFT: u32 = 8;
pub const NV0073_CTRL_DP_DATA_LINK_BW_1_62GBPS: u32 = 0x06;
pub const NV0073_CTRL_DP_DATA_LINK_BW_2_70GBPS: u32 = 0x0a;
pub const NV0073_CTRL_DP_DATA_LINK_BW_5_40GBPS: u32 = 0x14;
pub const NV0073_CTRL_DP_DATA_LINK_BW_8_10GBPS: u32 = 0x1e;
/// `data` target field, bits 22:19, sink = 0 (`ctrl0073dp.h:525-533`).
pub const NV0073_CTRL_DP_DATA_TARGET_SINK: u32 = 0x0;
/// `err` link-status bits (`ctrl0073dp.h:573-575`): 0 = connected,
/// 1 = disconnected/training failed.
pub const NV0073_CTRL_DP_ERR_LINK_STATUS_MASK: u32 = 0x1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpCtrl {
    pub subdevice: u32,
    pub display_id: u32,
    pub cmd: u32,
    pub data: u32,
    pub err: u32,
    pub retry_ms: u32,
    pub eight_lane_dpcd_base: u32,
}

impl Wire for DpCtrl {
    const SIZE: usize = 28;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            cmd: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            data: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
            err: checked_read(u32_at(bytes, 16), bytes, Self::SIZE)?,
            retry_ms: checked_read(u32_at(bytes, 20), bytes, Self::SIZE)?,
            eight_lane_dpcd_base: checked_read(u32_at(bytes, 24), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.display_id, Self::SIZE)?;
        put_u32(bytes, 8, self.cmd, Self::SIZE)?;
        put_u32(bytes, 12, self.data, Self::SIZE)?;
        put_u32(bytes, 16, self.err, Self::SIZE)?;
        put_u32(bytes, 20, self.retry_ms, Self::SIZE)?;
        put_u32(bytes, 24, self.eight_lane_dpcd_base, Self::SIZE)?;
        Ok(())
    }
}

/// `NV0073_CTRL_CMD_DP_AUXCH_CTRL (0x731341)` (`ctrl0073dp.h:151`).
/// 48 bytes. `bAddrOnly` is one `NvBool` at offset 8 (3 pad bytes follow).
/// `size` is 0-indexed on input, 1-indexed on return; `replyType` and
/// `retryTimeMs` are outputs.
pub const NV0073_CTRL_CMD_DP_AUXCH_CTRL: u32 = 0x731341;
/// Max AUX payload bytes (`ctrl0073dp.h:153`).
pub const NV0073_CTRL_DP_AUXCH_MAX_DATA_SIZE: usize = 16;
/// `cmd` type bit 3 (`ctrl0073dp.h:167-172`): 0 = I2C, 1 = AUX.
pub const NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX: u32 = 1 << 3;
/// `cmd` MOT bit 2 (I2C middle-of-transaction).
pub const NV0073_CTRL_DP_AUXCH_CMD_MOT: u32 = 1 << 2;
/// `cmd` request-type bits 1:0 (`ctrl0073dp.h:173-178`): write = 0,
/// read = 1, write-status = 2.
pub const NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE: u32 = 0x0;
pub const NV0073_CTRL_DP_AUXCH_CMD_REQ_READ: u32 = 0x1;
pub const NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE_STATUS: u32 = 0x2;
/// `addr` DPCD-address mask, bits 20:0 (`ctrl0073dp.h:179`).
pub const NV0073_CTRL_DP_AUXCH_ADDR_MASK: u32 = 0x1f_ffff;
/// `replyType` codes (`ctrl0073dp.h:181-189`).
pub const NV0073_CTRL_DP_AUXCH_REPLY_ACK: u32 = 0x0;
pub const NV0073_CTRL_DP_AUXCH_REPLY_NACK: u32 = 0x1;
pub const NV0073_CTRL_DP_AUXCH_REPLY_DEFER: u32 = 0x2;
pub const NV0073_CTRL_DP_AUXCH_REPLY_TIMEOUT: u32 = 0x3;
pub const NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK: u32 = 0x4;
pub const NV0073_CTRL_DP_AUXCH_REPLY_I2C_DEFER: u32 = 0x8;
/// Software-only invalid-argument sentinel (`ctrl0073dp.h:192-193`).
pub const NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT: u32 = 0xffff_ffff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpAuxchCtrl {
    pub subdevice: u32,
    pub display_id: u32,
    pub addr_only: bool,
    pub cmd: u32,
    pub addr: u32,
    pub data: [u8; NV0073_CTRL_DP_AUXCH_MAX_DATA_SIZE],
    pub size: u32,
    pub reply: u32,
    pub retry_ms: u32,
}

impl Wire for DpAuxchCtrl {
    const SIZE: usize = 48;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            display_id: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            addr_only: checked_read(u8_at(bytes, 8), bytes, Self::SIZE)? != 0,
            cmd: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
            addr: checked_read(u32_at(bytes, 16), bytes, Self::SIZE)?,
            data: checked_read(bytes_at::<16>(bytes, 20), bytes, Self::SIZE)?,
            size: checked_read(u32_at(bytes, 36), bytes, Self::SIZE)?,
            reply: checked_read(u32_at(bytes, 40), bytes, Self::SIZE)?,
            retry_ms: checked_read(u32_at(bytes, 44), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.display_id, Self::SIZE)?;
        put_u8(bytes, 8, u8::from(self.addr_only), Self::SIZE)?;
        put_u32(bytes, 12, self.cmd, Self::SIZE)?;
        put_u32(bytes, 16, self.addr, Self::SIZE)?;
        put_bytes(bytes, 20, &self.data, Self::SIZE)?;
        put_u32(bytes, 36, self.size, Self::SIZE)?;
        put_u32(bytes, 40, self.reply, Self::SIZE)?;
        put_u32(bytes, 44, self.retry_ms, Self::SIZE)?;
        Ok(())
    }
}

/// DSC caps tail of GET_CAPS (`ctrl0073common.h:62-70`): 1 `NvBool` +
/// 3 pad + 6 `NvU32` = 28 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DscCaps {
    pub supported: bool,
    pub format_mask: u32,
    pub line_buf_kb: u32,
    pub rate_buf_kb: u32,
    pub bpp_precision: u32,
    pub max_slices: u32,
    pub line_buf_depth: u32,
}

impl DscCaps {
    pub const SIZE: usize = 28;

    pub fn decode(bytes: &[u8], off: usize) -> Result<Self, WireError> {
        let end = off.saturating_add(Self::SIZE);
        if bytes.len() < end {
            return Err(WireError::Length {
                expected: end,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            supported: checked_read(u8_at(bytes, off), bytes, end)? != 0,
            format_mask: checked_read(u32_at(bytes, off + 4), bytes, end)?,
            line_buf_kb: checked_read(u32_at(bytes, off + 8), bytes, end)?,
            rate_buf_kb: checked_read(u32_at(bytes, off + 12), bytes, end)?,
            bpp_precision: checked_read(u32_at(bytes, off + 16), bytes, end)?,
            max_slices: checked_read(u32_at(bytes, off + 20), bytes, end)?,
            line_buf_depth: checked_read(u32_at(bytes, off + 24), bytes, end)?,
        })
    }

    pub fn encode(&self, bytes: &mut [u8], off: usize) -> Result<(), WireError> {
        let end = off.saturating_add(Self::SIZE);
        if bytes.len() < end {
            return Err(WireError::Length {
                expected: end,
                actual: bytes.len(),
            });
        }
        put_u8(bytes, off, u8::from(self.supported), end)?;
        put_u32(bytes, off + 4, self.format_mask, end)?;
        put_u32(bytes, off + 8, self.line_buf_kb, end)?;
        put_u32(bytes, off + 12, self.rate_buf_kb, end)?;
        put_u32(bytes, off + 16, self.bpp_precision, end)?;
        put_u32(bytes, off + 20, self.max_slices, end)?;
        put_u32(bytes, off + 24, self.line_buf_depth, end)?;
        Ok(())
    }
}

/// `NV0073_CTRL_CMD_DP_GET_CAPS (0x731369)` (`ctrl0073dp.h:1719`).
/// 64 bytes: 5 `NvU32`, 14 tight `NvBool`s, 2 pad bytes, then the 28-byte
/// DSC block at offset 36.
pub const NV0073_CTRL_CMD_DP_GET_CAPS: u32 = 0x731369;
/// `maxLinkRate` enum (`ctrl0073dp.h` GET_CAPS docs): 1 = HBR2,
/// 2 = HBR, 3 = RBR.
pub const NV0073_CTRL_DP_GET_CAPS_MAX_RATE_HBR2: u32 = 1;
pub const NV0073_CTRL_DP_GET_CAPS_MAX_RATE_HBR: u32 = 2;
pub const NV0073_CTRL_DP_GET_CAPS_MAX_RATE_RBR: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpGetCaps {
    pub subdevice: u32,
    pub sor_index: u32,
    pub max_link_rate: u32,
    pub dp_versions: u32,
    pub uhbr_supported: u32,
    pub multistream: bool,
    pub sc_enabled: bool,
    pub high_watermarks: bool,
    pub pc2_disabled: bool,
    pub single_head_mst: bool,
    pub fec_supported: bool,
    pub train_phy_repeater: bool,
    pub override_link_bw: bool,
    pub use_rg_flush: bool,
    pub support_downspread: bool,
    pub avoid_hbr3: bool,
    pub polling_dp_mst: bool,
    pub dp_tunneling_bug_war: bool,
    pub internal_dp_tunneling: bool,
    pub dsc: DscCaps,
}

impl Wire for DpGetCaps {
    const SIZE: usize = 64;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let flag = |off: usize| -> Result<bool, WireError> {
            Ok(checked_read(u8_at(bytes, off), bytes, Self::SIZE)? != 0)
        };
        Ok(Self {
            subdevice: checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?,
            sor_index: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            max_link_rate: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            dp_versions: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
            uhbr_supported: checked_read(u32_at(bytes, 16), bytes, Self::SIZE)?,
            multistream: flag(20)?,
            sc_enabled: flag(21)?,
            high_watermarks: flag(22)?,
            pc2_disabled: flag(23)?,
            single_head_mst: flag(24)?,
            fec_supported: flag(25)?,
            train_phy_repeater: flag(26)?,
            override_link_bw: flag(27)?,
            use_rg_flush: flag(28)?,
            support_downspread: flag(29)?,
            avoid_hbr3: flag(30)?,
            polling_dp_mst: flag(31)?,
            dp_tunneling_bug_war: flag(32)?,
            internal_dp_tunneling: flag(33)?,
            dsc: DscCaps::decode(bytes, 36)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.subdevice, Self::SIZE)?;
        put_u32(bytes, 4, self.sor_index, Self::SIZE)?;
        put_u32(bytes, 8, self.max_link_rate, Self::SIZE)?;
        put_u32(bytes, 12, self.dp_versions, Self::SIZE)?;
        put_u32(bytes, 16, self.uhbr_supported, Self::SIZE)?;
        let flags = [
            self.multistream,
            self.sc_enabled,
            self.high_watermarks,
            self.pc2_disabled,
            self.single_head_mst,
            self.fec_supported,
            self.train_phy_repeater,
            self.override_link_bw,
            self.use_rg_flush,
            self.support_downspread,
            self.avoid_hbr3,
            self.polling_dp_mst,
            self.dp_tunneling_bug_war,
            self.internal_dp_tunneling,
        ];
        let mut i = 0;
        while i < 14 {
            match flags.get(i) {
                Some(&b) => put_u8(bytes, 20 + i, u8::from(b), Self::SIZE)?,
                None => {
                    return Err(WireError::Length {
                        expected: 14,
                        actual: i,
                    })
                }
            }
            i += 1;
        }
        self.dsc.encode(bytes, 36)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ground truth: gcc-printed sizeof/offsetof of the open headers.
    // SYSTEM_GET_ACTIVE: ctrl0073system.h:664 (size 20, offsets 0/4/8/12/16).
    #[test]
    fn system_get_active_layout_matches_open_header() {
        assert_eq!(SystemGetActive::SIZE, 20);
        assert_eq!(NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE, 0x73010c);
        let req = SystemGetActive {
            subdevice: 0,
            head: 2,
            flags: 0,
            display_id: 0,
            stale_sor: 0,
        };
        let mut buf = [0u8; SystemGetActive::SIZE];
        req.encode(&mut buf).unwrap();
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
        assert_eq!(&buf[4..8], &[2, 0, 0, 0]);
        let back = SystemGetActive::decode(&buf).unwrap();
        assert_eq!(back, req);
        // 16-byte truncation (the gate-1 bug shape) must fail, not panic.
        assert!(SystemGetActive::decode(&buf[..16]).is_err());
        assert!(SystemGetActive::decode(&[]).is_err());
        let mut short = [0u8; 16];
        assert!(req.encode(&mut short).is_err());
    }

    #[test]
    fn system_get_active_16_r570_form_and_dispatch() {
        // R570 16-byte form (nouveau r570/nvrm/disp.h:213-219): same
        // command, no staleSorIndex tail. READ-ONLY either generation.
        const { assert!(NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE_IS_READ_ONLY) }
        assert_eq!(SystemGetActive16::SIZE, 16);
        let req = SystemGetActive16 {
            subdevice: 0,
            head: 1,
            flags: 0,
            display_id: 0x800,
        };
        let mut buf = [0u8; SystemGetActive16::SIZE];
        req.encode(&mut buf).unwrap();
        assert_eq!(&buf[4..8], &[1, 0, 0, 0]);
        assert_eq!(&buf[12..16], &0x800u32.to_le_bytes());
        assert_eq!(SystemGetActive16::decode(&buf).unwrap(), req);
        assert!(SystemGetActive16::decode(&buf[..15]).is_err());
        // Length dispatch: 16 -> V16, 20 -> V20, anything else Err.
        assert_eq!(
            decode_get_active_reply(&buf).unwrap(),
            GetActiveReply::V16(req)
        );
        let mut buf20 = [0u8; SystemGetActive::SIZE];
        let req20 = SystemGetActive {
            subdevice: 0,
            head: 1,
            flags: 0,
            display_id: 0x800,
            stale_sor: 3,
        };
        req20.encode(&mut buf20).unwrap();
        assert_eq!(
            decode_get_active_reply(&buf20).unwrap(),
            GetActiveReply::V20(req20)
        );
        assert!(decode_get_active_reply(&buf[..15]).is_err());
        assert!(decode_get_active_reply(&[0u8; 24]).is_err());
    }

    #[test]
    fn or_get_info_round_trip() {
        assert_eq!(SpecificOrGetInfo::SIZE, 56);
        let r = SpecificOrGetInfo {
            subdevice: 0,
            display_id: 0x11,
            index: 2,
            or_type: NV0073_CTRL_SPECIFIC_OR_TYPE_SOR,
            protocol: NV0073_CTRL_SPECIFIC_OR_PROTOCOL_DP_A,
            dither_type: 0,
            dither_algo: 1,
            location: 3,
            root_port_id: 0,
            dcb_index: 5,
            vbios_address: 0x1234_5678_9abc_def0,
            lit_by_vbios: true,
            disp_dynamic: false,
        };
        let mut buf = [0u8; SpecificOrGetInfo::SIZE];
        r.encode(&mut buf).unwrap();
        // Spot-check 8-aligned u64 and trailing NvBools.
        assert_eq!(u64_at(&buf, 40), Some(0x1234_5678_9abc_def0));
        assert_eq!(buf[48], 1);
        assert_eq!(buf[49], 0);
        assert_eq!(SpecificOrGetInfo::decode(&buf).unwrap(), r);
        assert!(SpecificOrGetInfo::decode(&buf[..55]).is_err());
    }

    #[test]
    fn connector_data_round_trip_and_count_guard() {
        assert_eq!(SpecificGetConnectorData::SIZE, 72);
        let mut entries = [ConnectorEntry {
            index: 0,
            conn_type: 0,
            location: 0,
        }; NV0073_CTRL_MAX_CONNECTORS];
        entries[0] = ConnectorEntry {
            index: 3,
            conn_type: 7,
            location: 1,
        };
        entries[1] = ConnectorEntry {
            index: 4,
            conn_type: 8,
            location: 0,
        };
        let r = SpecificGetConnectorData {
            subdevice: 0,
            display_id: 0x11,
            flags: NV0073_CTRL_SPECIFIC_CONNECTOR_DATA_FLAGS_PRESENT,
            ddc_partners: 0x11,
            count: 2,
            entries,
            platform: 1,
        };
        let mut buf = [0u8; SpecificGetConnectorData::SIZE];
        r.encode(&mut buf).unwrap();
        assert_eq!(u32_at(&buf, 16), Some(2));
        assert_eq!(u32_at(&buf, 68), Some(1));
        assert_eq!(SpecificGetConnectorData::decode(&buf).unwrap(), r);
        // count > 4 is rejected, never panics.
        let mut bad = buf;
        bad[16] = 5;
        assert!(SpecificGetConnectorData::decode(&bad).is_err());
    }

    #[test]
    fn dfp_get_info_round_trip() {
        assert_eq!(DfpGetInfo::SIZE, 16);
        let r = DfpGetInfo {
            subdevice: 0,
            display_id: 0x11,
            flags: NV0073_CTRL_DFP_SIGNAL_DP | NV0073_CTRL_DFP_FLAGS_HDMI_CAPABLE,
            uhbr_supported: 0,
        };
        let mut buf = [0u8; DfpGetInfo::SIZE];
        r.encode(&mut buf).unwrap();
        assert_eq!(DfpGetInfo::decode(&buf).unwrap(), r);
    }

    #[test]
    fn dp_link_config_round_trip() {
        assert_eq!(DpGetLinkConfig::SIZE, 24);
        let r = DpGetLinkConfig {
            subdevice: 0,
            display_id: 0x11,
            lane_count: NV0073_CTRL_DP_LANE_COUNT_4,
            link_bw: NV0073_CTRL_DP_LINK_BW_HBR3,
            dp2_link_bw: 0,
            fec_enabled: true,
        };
        let mut buf = [0u8; DpGetLinkConfig::SIZE];
        r.encode(&mut buf).unwrap();
        assert_eq!(u32_at(&buf, 8), Some(4));
        assert_eq!(u32_at(&buf, 12), Some(0x1e));
        assert_eq!(buf[20], 1);
        assert_eq!(DpGetLinkConfig::decode(&buf).unwrap(), r);
    }

    #[test]
    fn dp_ctrl_round_trip() {
        assert_eq!(DpCtrl::SIZE, 28);
        assert_eq!(NV0073_CTRL_CMD_DP_CTRL, 0x731343);
        let r = DpCtrl {
            subdevice: 0,
            display_id: 0x11,
            cmd: NV0073_CTRL_DP_CMD_SET_LANE_COUNT | NV0073_CTRL_DP_CMD_SET_LINK_BW,
            data: (4 & NV0073_CTRL_DP_DATA_LANE_COUNT_MASK)
                | (NV0073_CTRL_DP_DATA_LINK_BW_8_10GBPS << NV0073_CTRL_DP_DATA_LINK_BW_SHIFT),
            err: 0,
            retry_ms: 0,
            eight_lane_dpcd_base: 0,
        };
        let mut buf = [0u8; DpCtrl::SIZE];
        r.encode(&mut buf).unwrap();
        assert_eq!(u32_at(&buf, 8), Some(0x3));
        assert_eq!(u32_at(&buf, 12), Some(0x1e00 | 0x4));
        assert_eq!(DpCtrl::decode(&buf).unwrap(), r);
    }

    #[test]
    fn auxch_ctrl_round_trip_and_size_semantics() {
        assert_eq!(DpAuxchCtrl::SIZE, 48);
        assert_eq!(NV0073_CTRL_CMD_DP_AUXCH_CTRL, 0x731341);
        // DPCD link-config write: addr 0x100, 0-indexed size 0 = 1 byte.
        let r = DpAuxchCtrl {
            subdevice: 0,
            display_id: 0x11,
            addr_only: false,
            cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
            addr: 0x100,
            data: [0x1e, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            size: 0,
            reply: NV0073_CTRL_DP_AUXCH_REPLY_ACK,
            retry_ms: 0,
        };
        let mut buf = [0u8; DpAuxchCtrl::SIZE];
        r.encode(&mut buf).unwrap();
        assert_eq!(buf[8], 0); // NvBool false, pad follows
        assert_eq!(u32_at(&buf, 12), Some(0x8));
        assert_eq!(u32_at(&buf, 16), Some(0x100));
        assert_eq!(buf[20], 0x1e);
        assert_eq!(DpAuxchCtrl::decode(&buf).unwrap(), r);
        // I2C read shape: MOT + READ bits.
        let q = DpAuxchCtrl {
            cmd: NV0073_CTRL_DP_AUXCH_CMD_MOT | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
            ..r
        };
        let mut qb = [0u8; DpAuxchCtrl::SIZE];
        q.encode(&mut qb).unwrap();
        assert_eq!(u32_at(&qb, 12), Some(0x4 | 0x1));
    }

    #[test]
    fn get_caps_layout_and_bool_run() {
        assert_eq!(DpGetCaps::SIZE, 64);
        assert_eq!(DscCaps::SIZE, 28);
        assert_eq!(NV0073_CTRL_CMD_DP_GET_CAPS, 0x731369);
        let r = DpGetCaps {
            subdevice: 0,
            sor_index: 2,
            max_link_rate: NV0073_CTRL_DP_GET_CAPS_MAX_RATE_HBR2,
            dp_versions: 0x3,
            uhbr_supported: 0,
            multistream: true,
            sc_enabled: false,
            high_watermarks: true,
            pc2_disabled: false,
            single_head_mst: false,
            fec_supported: true,
            train_phy_repeater: false,
            override_link_bw: false,
            use_rg_flush: false,
            support_downspread: true,
            avoid_hbr3: false,
            polling_dp_mst: false,
            dp_tunneling_bug_war: false,
            internal_dp_tunneling: false,
            dsc: DscCaps {
                supported: true,
                format_mask: 0xf,
                line_buf_kb: 64,
                rate_buf_kb: 32,
                bpp_precision: 8,
                max_slices: 4,
                line_buf_depth: 9,
            },
        };
        let mut buf = [0u8; DpGetCaps::SIZE];
        r.encode(&mut buf).unwrap();
        // Tight NvBool run starts at 20; DSC block at 36.
        assert_eq!(buf[20], 1);
        assert_eq!(buf[21], 0);
        assert_eq!(u32_at(&buf, 8), Some(1));
        assert_eq!(u32_at(&buf, 40), Some(0xf));
        assert_eq!(DpGetCaps::decode(&buf).unwrap(), r);
    }

    // Fuzz-style: arbitrary bytes must decode to Ok or Err, never panic.
    // A 32-bit LCG feeds every decoder at every length 0..=96.
    fn lcg(state: &mut u64) -> u8 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*state >> 33) as u8
    }

    #[test]
    fn fuzz_decoders_never_panic() {
        let mut lens = 0usize;
        while lens <= 96 {
            let mut st: u64 = 0x243f_6a88_85a3_08d3 ^ (lens as u64);
            let mut buf = [0u8; 96];
            let mut i = 0;
            while i < lens {
                buf[i] = lcg(&mut st);
                i += 1;
            }
            let b = &buf[..lens];
            let _ = SystemGetActive::decode(b);
            let _ = SpecificOrGetInfo::decode(b);
            let _ = SpecificGetConnectorData::decode(b);
            let _ = DfpGetInfo::decode(b);
            let _ = DpGetLinkConfig::decode(b);
            let _ = DpCtrl::decode(b);
            let _ = DpAuxchCtrl::decode(b);
            let _ = DpGetCaps::decode(b);
            // Decoded values must also re-encode without panic.
            if let Ok(v) = DpAuxchCtrl::decode(b) {
                let mut t = [0u8; 48];
                let _ = v.encode(&mut t);
            }
            if let Ok(v) = DpGetCaps::decode(b) {
                let mut t = [0u8; 64];
                let _ = v.encode(&mut t);
            }
            lens += 1;
        }
    }

    #[test]
    fn sizes_match_gcc_ground_truth() {
        // Cross-checked with gcc against the open headers; see module docs.
        assert_eq!(SystemGetActive::SIZE, 20);
        assert_eq!(SpecificOrGetInfo::SIZE, 56);
        assert_eq!(SpecificGetConnectorData::SIZE, 72);
        assert_eq!(ConnectorEntry::SIZE, 12);
        assert_eq!(DfpGetInfo::SIZE, 16);
        assert_eq!(DpGetLinkConfig::SIZE, 24);
        assert_eq!(DpCtrl::SIZE, 28);
        assert_eq!(DpAuxchCtrl::SIZE, 48);
        assert_eq!(DpGetCaps::SIZE, 64);
    }
}
