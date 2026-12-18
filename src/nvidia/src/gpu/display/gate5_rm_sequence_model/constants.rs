/// `NV04_DISPLAY_COMMON` allocation class (`class/cl0073.h:38`).
pub const NV04_DISPLAY_COMMON: u32 = 0x73;

/// `NVC670_DISPLAY` allocation class (`class/clc670.h:32`).
pub const NVC670_DISPLAY: u32 = 0xc670;

// Read-only query controls (gate-1 eligible per docs/GATE1_RM_CONTROL_AUDIT.md).
/// `NV0073_CTRL_CMD_SYSTEM_GET_NUM_HEADS` (`ctrl0073system.h:132`); 12 B.
pub const CMD_SYSTEM_GET_NUM_HEADS: u32 = 0x730102;

/// `NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED` (`ctrl0073system.h:311`); 12 B.
pub const CMD_SYSTEM_GET_SUPPORTED: u32 = 0x730107;

/// `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE` (`ctrl0073system.h:660`); 20 B.
pub const CMD_SYSTEM_GET_ACTIVE: u32 = 0x73010c;

/// `NV0073_CTRL_CMD_SPECIFIC_GET_ALL_HEAD_MASK` (`ctrl0073specific.h:1666`); 8 B.
pub const CMD_SPECIFIC_GET_ALL_HEAD_MASK: u32 = 0x730287;

/// `NV0073_CTRL_CMD_DFP_GET_INFO` (`ctrl0073dfp.h:123`); 16 B.
pub const CMD_DFP_GET_INFO: u32 = 0x731140;

/// `NV0073_CTRL_CMD_DP_GET_LINK_CONFIG` (`ctrl0073dp.h:1319`); 24 B.
pub const CMD_DP_GET_LINK_CONFIG: u32 = 0x731360;

// Mutating controls (gate 5 only; AUX at gate 4a is the separate
// `dp_train_sequence` planner and never appears here).
/// `NV0073_CTRL_CMD_DFP_ASSIGN_SOR` (`ctrl0073dfp.h:602`); 80 B.
pub const CMD_DFP_ASSIGN_SOR: u32 = 0x731152;

/// `NV0073_CTRL_CMD_DP_MAIN_LINK_CTRL` (`ctrl0073dp.h:1038`); 12 B.
pub const CMD_DP_MAIN_LINK_CTRL: u32 = 0x731356;

/// `NV0073_CTRL_CMD_DP_CTRL` (`ctrl0073dp.h:441`); 28 B.
pub const CMD_DP_CTRL: u32 = 0x731343;

/// `NV0073_CTRL_CMD_DP_SET_AUDIO_MUTESTREAM` (`ctrl0073dp.h:1092`); 12 B.
pub const CMD_DP_SET_AUDIO_MUTESTREAM: u32 = 0x731359;

/// `NV0073_CTRL_CMD_DFP_SET_AUDIO_ENABLE` (`ctrl0073dfp.h:477`); 12 B.
pub const CMD_DFP_SET_AUDIO_ENABLE: u32 = 0x731150;

/// `NV0073_CTRL_CMD_SPECIFIC_SET_MONITOR_POWER` (`ctrl0073specific.h:2319`); 20 B.
pub const CMD_SPECIFIC_SET_MONITOR_POWER: u32 = 0x730295;

/// `NV0073_CTRL_CMD_SPECIFIC_SET_OD_PACKET` (`ctrl0073specific.h:1766`); 60 B.
pub const CMD_SPECIFIC_SET_OD_PACKET: u32 = 0x730288;

/// `NV0073_CTRL_CMD_SPECIFIC_SET_OD_PACKET_CTRL` (`ctrl0073specific.h:1872`);
/// 16 B. HDMI-only in open nvkms (`nvkms-evo1.c:251`); excluded from the
/// DP sequence — rollback disables packets via SET_OD_PACKET instead.
pub const CMD_SPECIFIC_SET_OD_PACKET_CTRL: u32 = 0x730289;

/// `NV0073_CTRL_CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR`
/// (`ctrl0073system.h:1625`); 20 B.
pub const CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR: u32 = 0x73012f;

/// `NV5070_CTRL_CMD_SET_SOR_FLUSH_MODE` (`ctrl/ctrl5070/ctrl5070or.h:427`);
/// 20 B, issued on the NV50 display handle, not NV04_DISPLAY_COMMON.
pub const CMD_SET_SOR_FLUSH_MODE: u32 = 0x50700457;

/// `NV0073_CTRL_CMD_DP_NOTIFY_LT` (`ctrl0073dp.h:3689`); 12 B. Issued by
/// DPLib (`dp_evoadapter.cpp:1448,1680`) to bracket RM link training.
pub const CMD_DP_NOTIFY_LT: u32 = 0x73138f;

/// `NV0073_CTRL_CMD_DP_CONFIGURE_FEC` (`ctrl0073dp.h:2296`); 12 B. GPU-side
/// FEC enable after LT (`ctrl0073dp.h:356-359`); sink FEC-ready is set by
/// RM during DP_CTRL when cmd ENABLE_FEC is set.
pub const CMD_DP_CONFIGURE_FEC: u32 = 0x73137a;

/// `NV0073_CTRL_CMD_DP_AUXCH_CTRL` (`ctrl0073dp.h:151`); 48 B (abi codec
/// `DpAuxchCtrl`). Host sink configuration/status only — never trains.
pub const CMD_DP_AUXCH_CTRL: u32 = 0x731341;

/// `NV0073_CTRL_CMD_DP_CONFIG_STREAM` (`ctrl0073dp.h:1473`); 84 B. SST
/// stream params after training, before the core update (nouveau
/// `nouveau_dp_train` then `nv50_sor_dp_watermark_sst`).
pub const CMD_DP_CONFIG_STREAM: u32 = 0x731362;

/// DPCD `SET_POWER` register (`dpcd.h:993`); D0_NORMAL=1, D3_PWRDWN=2
/// (`dpcd.h:996-997`). Written via AUX by DPLib `setPowerState`
/// (`dp_configcaps.cpp:1998`) before LT for sleepy panels.
pub const DPCD_SET_POWER_ADDR: u32 = 0x600;

pub const DPCD_SET_POWER_D0: u8 = 0x01;

pub const DPCD_SET_POWER_D3: u8 = 0x02;

/// Max CR-failure RBR fallback rounds (`NV_DP_RBR_FALLBACK_MAX_TRIES`,
/// `src/common/inc/displayport/displayport.h:870`).
pub const MAX_RBR_FALLBACK_TRIES: u32 = 3;

/// Max SORs (`NV0073_CTRL_CMD_DFP_ASSIGN_SOR_MAX_SORS`, `ctrl0073dfp.h:604`).
pub const MAX_SORS: usize = 4;

/// Max OD packet bytes (`NV0073_CTRL_SET_OD_MAX_PACKET_SIZE`,
/// `ctrl0073specific.h:1768`).
pub const MAX_OD_PACKET: usize = 36;

/// Max planned steps (happy path + rollback headroom).
pub const MAX_STEPS: usize = 32;

/// Hard cap on DP_CTRL retries on `NVOS_STATUS_ERROR_RETRY` (model bound;
/// open nvkms force-falls-back to fake training instead — see OQ-7).
pub const MAX_DP_CTRL_ATTEMPTS: u32 = 3;

/// `NV0073_CTRL_DFP_ASSIGN_SOR_FLAGS_AUDIO_DEFAULT` (`ctrl0073dfp.h:620`):
/// RM does not check audio capability. Used here because audio is disabled
/// for the first modeset; `_AUDIO_OPTIMAL` (1) would fail the call when no
/// audio-capable SOR exists.
pub const ASSIGN_SOR_AUDIO_DEFAULT: u32 = 0;

/// `NV0073_CTRL_DFP_SOR_TYPE_SINGLE` (`ctrl0073dfp.h:535`).
pub const SOR_TYPE_SINGLE: u32 = 1;

/// `NV0073_CTRL_DFP_SOR_TYPE_2H1OR_PRIMARY` (`ctrl0073dfp.h:536`).
pub const SOR_TYPE_PRIMARY: u32 = 2;

/// `NV0073_CTRL_DFP_FLAGS_SIGNAL_DISPLAYPORT` (`ctrl0073dfp.h:140`).
pub const DFP_SIGNAL_DP: u32 = 3;

/// `NV0073_CTRL_DP_MAIN_LINK_CTRL_POWER_STATE_POWERDOWN` (`ctrl0073dp.h:1056`).
pub const MAIN_LINK_POWER_DOWN: u32 = 0;

/// `NV0073_CTRL_DP_MAIN_LINK_CTRL_POWER_STATE_POWERUP` (`ctrl0073dp.h:1057`).
pub const MAIN_LINK_POWER_UP: u32 = 1;

/// `NV0073_CTRL_DP_AUDIO_MUTESTREAM_MUTE_ENABLE` (`ctrl0073dp.h:1104`).
pub const AUDIO_MUTE_ENABLE: u32 = 1;

/// `NV0073_CTRL_SPECIFIC_SET_MONITOR_POWER_OFF` (`ctrl0073specific.h:2332`).
pub const MONITOR_POWER_OFF: u32 = 0;

/// `NV0073_CTRL_SPECIFIC_SET_MONITOR_POWER_ON` (`ctrl0073specific.h:2333`).
pub const MONITOR_POWER_ON: u32 = 1;

/// DP_CTRL `cmd` bit 31 `DISABLE_LINK_CONFIG` (`ctrl0073dp.h:516-518`),
/// rollback only.
pub const DP_CMD_DISABLE_LINK_CONFIG: u32 = 1 << 31;

/// DP_CTRL `cmd` bit 7 `SET_ENHANCED_FRAMING` (`ctrl0073dp.h:475`).
pub const DP_CMD_SET_ENHANCED_FRAMING: u32 = 1 << 7;

/// DP_CTRL `cmd` bit 4 `SET_FORMAT_MODE` (`ctrl0073dp.h:462`); 0 = single
/// stream (MST off), 1 = multi-stream. First modeset is SST-only.
pub const DP_CMD_SET_FORMAT_MODE_MST: u32 = 1 << 4;

/// DP_CTRL `cmd` bit 5 `FAST_LINK_TRAINING` (`ctrl0073dp.h:463`).
pub const DP_CMD_FAST_LINK_TRAINING: u32 = 1 << 5;

/// DP_CTRL `cmd` bit 6 `NO_LINK_TRAINING` (`ctrl0073dp.h:466`).
pub const DP_CMD_NO_LINK_TRAINING: u32 = 1 << 6;

/// DP_CTRL `cmd` bit 9 `SKIP_HW_PROGRAMMING` (`ctrl0073dp.h:484`); DPLib
/// `bSkipLt` (e.g. after flush shutdown, `dp_connectorimpl.cpp:7504-7507`).
pub const DP_CMD_SKIP_HW_PROGRAMMING: u32 = 1 << 9;

/// DP_CTRL `cmd` bit 14 `FALLBACK_CONFIG` (`ctrl0073dp.h:505`); set on every
/// attempt after the first failure (`dp_evoadapter.cpp:1593`).
pub const DP_CMD_FALLBACK_CONFIG: u32 = 1 << 14;

/// DP_CTRL `cmd` bit 15 `ENABLE_FEC` (`ctrl0073dp.h:508`).
pub const DP_CMD_ENABLE_FEC: u32 = 1 << 15;

/// DP_CTRL `cmd` bit 2 `DISABLE_DOWNSPREAD` (`ctrl0073dp.h:459`).
pub const DP_CMD_DISABLE_DOWNSPREAD: u32 = 1 << 2;

/// DP_CTRL `cmd` bit 8 `USE_DOWNSPREAD_SETTING_FORCE` (`ctrl0073dp.h:478`).
pub const DP_CMD_USE_DOWNSPREAD_FORCE: u32 = 1 << 8;

/// Post-LT adjustment bounds (`displayport.h:881-882`): at most 6 adjust
/// requests, 200 ms total timer (`dp_connectorimpl.cpp:6995-7010`).
pub const POST_LT_ADJ_REQ_LIMIT: u32 = 6;

pub const POST_LT_ADJ_REQ_TIMER_MS: u32 = 200;

/// DP_CTRL `err` bit 4 `CLOCK_RECOVERY` (`ctrl0073dp.h:554`).
pub const DP_ERR_CLOCK_RECOVERY: u32 = 1 << 4;

/// DP_CTRL `err` bit 5 `CHANNEL_EQUALIZATION` (`ctrl0073dp.h:557`).
pub const DP_ERR_CHANNEL_EQUALIZATION: u32 = 1 << 5;

/// DP_CTRL `err` bit 7 `ENABLE_FEC` (`ctrl0073dp.h:563`).
pub const DP_ERR_ENABLE_FEC: u32 = 1 << 7;

/// DP_CTRL `err` bit 29 `LINK_STATUS_DISCONNECTED` (`ctrl0073dp.h:569`).
pub const DP_ERR_DISCONNECTED: u32 = 1 << 29;

/// DP_CTRL `err` bits 11:8 `CR_DONE_LANE` (`ctrl0073dp.h:566`).
pub const DP_ERR_CR_DONE_LANE_SHIFT: u32 = 8;

/// DP_CTRL `data` bit 18 `SET_ENHANCED_FRAMING_YES` (`ctrl0073dp.h:531`).
pub const DP_DATA_ENHANCED_FRAMING: u32 = 1 << 18;

/// OD_PACKET `transmitControl` ENABLE bit 0 (`ctrl0073specific.h:1782`).
pub const OD_TRANSMIT_ENABLE: u32 = 1;

/// OD_PACKET GCP AVMute packet payload length incl. 3-byte HDR
/// (`ctrl0073specific.h:1682`: "HDR + 7 bytes"). The HDR type byte value
/// itself is caller-supplied; see OQ-6.
pub const OD_GCP_PACKET_SIZE: u32 = 10;

/// OD_PACKET AVI infoframe payload length incl. HDR
/// (`ctrl0073specific.h:1684`: "HDR + 14 bytes").
pub const OD_AVI_PACKET_SIZE: u32 = 17;
