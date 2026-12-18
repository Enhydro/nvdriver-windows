use super::constants::{
    DP_CMD_DISABLE_DOWNSPREAD, DP_CMD_ENABLE_FEC, DP_CMD_FALLBACK_CONFIG,
    DP_CMD_FAST_LINK_TRAINING, DP_CMD_NO_LINK_TRAINING, DP_CMD_SET_ENHANCED_FRAMING,
    DP_CMD_USE_DOWNSPREAD_FORCE, DP_DATA_ENHANCED_FRAMING, MAX_OD_PACKET,
};
use super::gate_policy::{PlanError, TrainType};
use super::params_route::{put_u32, put_u8};

/// `NVC670_ALLOCATION_PARAMETERS` (`class/clc670.h:36-40`), 12 B:
/// numHeads 0, numSors 4, numDsis 8. NOTE (X1): despite this struct
/// existing, open RM clients allocate the NVC670 root with empty params
/// (nouveau `nvkm_gsp_rm_alloc(..., 0, ...)`, `r535/disp.c:1428-1429`;
/// this repo's KMD passes `&[]`). Kept for layout reference only; the
/// planner emits `(0, 0)` for AllocNvc670Display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nvc670AllocParams {
    pub num_heads: u32,
    pub num_sors: u32,
    pub num_dsis: u32,
}

impl Nvc670AllocParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.num_heads);
        put_u32(out, 4, self.num_sors);
        put_u32(out, 8, self.num_dsis);
    }
}

/// `NV0073_CTRL_SPECIFIC_SET_OD_PACKET_PARAMS`
/// (`ctrl0073specific.h:1772-1780`), 60 B. Offsets gcc-verified: sub 0,
/// displayId 4, transmitControl 8, packetSize 12, targetHead 16,
/// bUsePsrHeadforSdp 20 (NvBool), aPacket 21 (tight, 36 B, tail-padded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetOdPacketParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub transmit_control: u32,
    pub packet_size: u32,
    pub target_head: u32,
    pub packet: [u8; MAX_OD_PACKET],
}

impl SetOdPacketParams {
    pub const SIZE: usize = 60;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.transmit_control);
        put_u32(out, 12, self.packet_size);
        put_u32(out, 16, self.target_head);
        // bUsePsrHeadforSdp = false (0) for the derived-head path.
        let n = self.packet_size.min(MAX_OD_PACKET as u32) as usize;
        if let (Some(dst), Some(src)) = (out.get_mut(21..21 + n), self.packet.get(..n)) {
            for (d, v) in dst.iter_mut().zip(src.iter()) {
                *d = *v;
            }
        }
    }
}

/// `NV0073_CTRL_DP_MAIN_LINK_CTRL_PARAMS` (`ctrl0073dp.h:1044-1048`), 12 B:
/// sub 0, displayId 4, ctrl 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpMainLinkCtrlParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub ctrl: u32,
}

impl DpMainLinkCtrlParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.ctrl);
    }
}

/// `NV0073_CTRL_DP_SET_AUDIO_MUTESTREAM_PARAMS` (`ctrl0073dp.h:1098-1102`),
/// 12 B: sub 0, displayId 4, mute 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpSetAudioMuteParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub mute: u32,
}

impl DpSetAudioMuteParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.mute);
    }
}

/// `NV0073_CTRL_DFP_SET_AUDIO_ENABLE_PARAMS` (`ctrl0073dfp.h:483-487`),
/// 12 B: sub 0, displayId 4, enable 8 (NvBool).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DfpSetAudioEnableParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub enable: bool,
}

impl DfpSetAudioEnableParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.enable));
    }
}

/// `NV0073_CTRL_SPECIFIC_SET_MONITOR_POWER_PARAMS`
/// (`ctrl0073specific.h:2325-2331`), 20 B: sub 0, displayId 4,
/// powerState 8, headIdx 12, bForceMonitorState 16 (NvBool).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetMonitorPowerParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub power_state: u32,
    pub head_idx: u32,
    pub force: bool,
}

impl SetMonitorPowerParams {
    pub const SIZE: usize = 20;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.power_state);
        put_u32(out, 12, self.head_idx);
        put_u8(out, 16, u8::from(self.force));
    }
}

/// `NV0073_CTRL_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR_PARAMS`
/// (`ctrl0073system.h:1629-1636`), 20 B: sub 0, displayId 4,
/// bArmLWSV 8 (NvBool), bVrrState 9 (NvBool), vActive 12, vfp 16.
/// Only the disarm encoding (`bArmLWSV=false`) is used for a full modeset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmLightweightSupervisorParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub arm: bool,
    pub vrr_state: bool,
    pub v_active: u32,
    pub vfp: u32,
}

impl ArmLightweightSupervisorParams {
    pub const SIZE: usize = 20;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.arm));
        put_u8(out, 9, u8::from(self.vrr_state));
        put_u32(out, 12, self.v_active);
        put_u32(out, 16, self.vfp);
    }
}

/// `NV5070_CTRL_SET_SOR_FLUSH_MODE_PARAMS`
/// (`ctrl/ctrl5070/ctrl5070or.h:431-440`), 20 B: base.subdeviceIndex 0,
/// sorNumber 4, bEnable 8, bImmediate 9, headMask 12 (gcc-verified).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetSorFlushModeParams {
    pub subdevice_index: u32,
    pub sor_number: u32,
    pub enable: bool,
    pub immediate: bool,
    pub head_mask: u32,
}

impl SetSorFlushModeParams {
    pub const SIZE: usize = 20;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice_index);
        put_u32(out, 4, self.sor_number);
        put_u8(out, 8, u8::from(self.enable));
        put_u8(out, 9, u8::from(self.immediate));
        put_u32(out, 12, self.head_mask);
    }
}

/// `NV0073_CTRL_DP_NOTIFY_LT_PARAMS` (`ctrl0073dp.h:3683-3687`), 12 B:
/// sub 0, displayId 4, bLTInProgress 8 (NvBool). Mutating: informs RM that
/// training is in progress (RM may e.g. enable audio/flush handling).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpNotifyLtParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub lt_in_progress: bool,
}

impl DpNotifyLtParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.lt_in_progress));
    }
}

/// `NV0073_CTRL_CMD_DP_CONFIGURE_FEC_PARAMS` (`ctrl0073dp.h:2300-2304`),
/// 12 B: sub 0, displayId 4, bEnableFec 8 (NvBool). GPU-side FEC switch after
/// LT; called by DPLib `configureFec` (`dp_evoadapter.cpp:2357`) following
/// the LT-to-FEC latency sleep when FEC was trained (`dp_connectorimpl.cpp:7358`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigureFecParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub enable: bool,
}

impl ConfigureFecParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.enable));
    }
}

/// `NV0073_CTRL_CMD_DP_CONFIG_STREAM_PARAMS` (`ctrl0073dp.h:1477-1505`),
/// 84 B (gcc-verified): sub@0 head@4 sorIndex@8 dpLink@12 (0=A, 1=B),
/// bEnableOverride@16, bMST@17, singleHeadMultistreamMode@20,
/// hBlankSym@24, vBlankSym@28, colorFormat@32, bEnableTwoHeadOneOr@36,
/// MST block@40 (slotStart40 slotEnd44 PBN48 Timeslice52 sendACT56
/// pipeline60 audioRight64), SST block@68 (enhancedFraming68 tuSize72
/// waterMark76 audioRight80). With `bEnableOverride=0` no other field
/// has effect (header doc) — the rollback undo encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpConfigStreamParams {
    pub subdevice: u32,
    pub head: u32,
    pub sor_index: u32,
    pub dp_link_b: bool,
    pub enable_override: bool,
    pub multistream: bool,
    pub single_head_multistream_mode: u32,
    pub hblank_sym: u32,
    pub vblank_sym: u32,
    pub color_format: u32,
    pub enable_two_head_one_or: bool,
    // MST block (unused for SST).
    pub slot_start: u32,
    pub slot_end: u32,
    pub pbn: u32,
    pub timeslice: u32,
    pub send_act: bool,
    pub single_head_mst_pipeline: u32,
    pub audio_over_right_panel_mst: bool,
    // SST block.
    pub enhanced_framing: bool,
    pub tu_size: u32,
    pub watermark: u32,
    pub audio_over_right_panel_sst: bool,
}

impl DpConfigStreamParams {
    pub const SIZE: usize = 84;
    /// SST defaults mirroring nouveau `r535_dp_sst` (`r535/disp.c:444-470`):
    /// override on, MST off, tuSize=64, audio-over-right off. Watermark/
    /// blank symbols are caller timing values (0 = unset, OQ-12).
    pub const fn sst_default(head: u32, sor_index: u32, dp_link_b: bool) -> Self {
        Self {
            subdevice: 0,
            head,
            sor_index,
            dp_link_b,
            enable_override: true,
            multistream: false,
            single_head_multistream_mode: 0,
            hblank_sym: 0,
            vblank_sym: 0,
            color_format: 0,
            enable_two_head_one_or: false,
            slot_start: 0,
            slot_end: 0,
            pbn: 0,
            timeslice: 0,
            send_act: false,
            single_head_mst_pipeline: 0,
            audio_over_right_panel_mst: false,
            enhanced_framing: true,
            tu_size: 64,
            watermark: 0,
            audio_over_right_panel_sst: false,
        }
    }
    /// Fill watermark/blank symbols from the nouveau-ported calculator
    /// (`dp_stream_params`, G5-3d/Y6). Does not change the plan shape:
    /// `sst_default` still encodes zeroes until this is applied.
    pub fn apply_stream_params(
        &mut self,
        p: &crate::gpu::display::dp_stream_params::DpStreamParams,
    ) {
        self.watermark = p.watermark;
        self.hblank_sym = p.h_blank_sym;
        self.vblank_sym = p.v_blank_sym;
        self.tu_size = p.tu_size;
    }
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.head);
        put_u32(out, 8, self.sor_index);
        put_u32(out, 12, u32::from(self.dp_link_b));
        put_u8(out, 16, u8::from(self.enable_override));
        put_u8(out, 17, u8::from(self.multistream));
        put_u32(out, 20, self.single_head_multistream_mode);
        put_u32(out, 24, self.hblank_sym);
        put_u32(out, 28, self.vblank_sym);
        put_u32(out, 32, self.color_format);
        put_u8(out, 36, u8::from(self.enable_two_head_one_or));
        put_u32(out, 40, self.slot_start);
        put_u32(out, 44, self.slot_end);
        put_u32(out, 48, self.pbn);
        put_u32(out, 52, self.timeslice);
        put_u8(out, 56, u8::from(self.send_act));
        put_u32(out, 60, self.single_head_mst_pipeline);
        put_u8(out, 64, u8::from(self.audio_over_right_panel_mst));
        put_u8(out, 68, u8::from(self.enhanced_framing));
        put_u32(out, 72, self.tu_size);
        put_u32(out, 76, self.watermark);
        put_u8(out, 80, u8::from(self.audio_over_right_panel_sst));
    }
}

/// Encode one native-AUX write of a single byte (DPCD sink power), via the
/// abi `DpAuxchCtrl` codec: cmd = AUX-read/write bits, size 0-based
/// (`dp_evoadapter.cpp:1038-1110` — size = requested-1).
pub fn encode_aux_write_u8(display_id: u32, addr: u32, value: u8, out: &mut [u8; 48]) {
    use nv_win_abi::Wire as _;
    let mut data = [0u8; nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_MAX_DATA_SIZE];
    data[0] = value;
    let c = nv_win_abi::rm_display_ctrl::DpAuxchCtrl {
        subdevice: 0,
        display_id,
        addr_only: false,
        cmd: nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX
            | nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
        addr: addr & nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_ADDR_MASK,
        data,
        size: 0,
        reply: 0,
        retry_ms: 0,
    };
    let _ = c.encode(out);
}

/// Build the DP_CTRL `cmd`/`data` words for SST training, mirroring
/// `nvkms-evo.c:9458-9476`: SET_LANE_COUNT | SET_LINK_BW |
/// SET_ENHANCED_FRAMING, FORMAT_MODE single-stream (MST bit clear),
/// data = linkBW<<8 | laneCount | target=sink(0) | enhanced-framing data
/// bit. Returns `Err(BadDpCtrlWord)` for lane counts outside {1,2,4,8} or
/// a zero link-BW code (DPCD codes: 0x06/0x0a/0x14/0x1e per
/// `ctrl0073dp.h:519-524`; the full DP2 set is the caller's `link_bw`).
pub fn dp_ctrl_train_words(lane_count: u32, link_bw: u32) -> Result<(u32, u32), PlanError> {
    match lane_count {
        1 | 2 | 4 | 8 => {}
        _ => return Err(PlanError::BadDpCtrlWord),
    }
    if link_bw == 0 {
        return Err(PlanError::BadDpCtrlWord);
    }
    let cmd = nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_CMD_SET_LANE_COUNT
        | nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_CMD_SET_LINK_BW
        | DP_CMD_SET_ENHANCED_FRAMING;
    let data = (link_bw << 8) | lane_count | DP_DATA_ENHANCED_FRAMING;
    Ok((cmd, data))
}

/// Full DP_CTRL words mirroring `EvoMainLink::train` cmd assembly
/// (`dp_evoadapter.cpp:1385-1410`): base SST words plus FAST/NO flag,
/// FEC enable bit, and FALLBACK bit on fallback attempts. Downspread
/// force bits are leave-default here (sink/GPU support-dependent, OQ-9).
pub fn dp_ctrl_words_full(
    lane_count: u32,
    link_bw: u32,
    train_type: TrainType,
    fec_requested: bool,
    is_fallback: bool,
) -> Result<(u32, u32), PlanError> {
    dp_ctrl_words_full_ds(
        lane_count,
        link_bw,
        train_type,
        fec_requested,
        is_fallback,
        false,
    )
}

/// Full words with downspread control (OQ-9): when the GPU/sink does not
/// support downspread, the sink disables it, or the regkey forces it,
/// DPLib sets USE_DOWNSPREAD_SETTING=FORCE (bit 8) + DISABLE_DOWNSPREAD
/// (bit 2) (`dp_evoadapter.cpp:1422-1427`).
pub fn dp_ctrl_words_full_ds(
    lane_count: u32,
    link_bw: u32,
    train_type: TrainType,
    fec_requested: bool,
    is_fallback: bool,
    force_disable_downspread: bool,
) -> Result<(u32, u32), PlanError> {
    let (mut cmd, data) = dp_ctrl_train_words(lane_count, link_bw)?;
    match train_type {
        TrainType::Normal => {}
        TrainType::Fast => cmd |= DP_CMD_FAST_LINK_TRAINING,
        TrainType::NoTraining => cmd |= DP_CMD_NO_LINK_TRAINING,
    }
    if fec_requested {
        cmd |= DP_CMD_ENABLE_FEC;
    }
    if is_fallback {
        cmd |= DP_CMD_FALLBACK_CONFIG;
    }
    if force_disable_downspread {
        cmd |= DP_CMD_USE_DOWNSPREAD_FORCE | DP_CMD_DISABLE_DOWNSPREAD;
    }
    Ok((cmd, data))
}
