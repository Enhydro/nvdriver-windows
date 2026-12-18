use super::buffers::BufReader;
use super::constants::{
    GSP_CONTROL_REPLY_MIN_BYTES, NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT,
    NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES,
    NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN,
    NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA, NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES,
    NV2080_ENGINE_TYPE_NULL, NV2080_GPU_MAX_ENGINES_LIST_SIZE, SIZE_NV2080_FIFO_DEVICE_ENTRY,
    SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS, SIZE_NV2080_FIFO_GET_INFO_PARAMS,
    SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS, SIZE_NV2080_FIFO_INFO_ENTRY,
    SIZE_NV2080_FIFO_MEM_INFO, SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS,
    SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS, SIZE_NV_CHANNEL_ALLOC_PARAMS,
};
use super::status::{decode_rm_status, ChannelAllocError, DecodedRmStatus};
use super::wire_layouts::{
    WireNv2080FifoChannelMemInfo, WireNv2080FifoDeviceEntry, WireNv2080FifoGetChannelMemInfoParams,
    WireNv2080FifoMemInfo, WireNv2080GpuGetEnginesV2Params, WireNvChannelAllocParams,
};
use core::mem::offset_of;

// ---------------------------------------------------------------------------
// (3) Bounds-Checked Reply Decoders
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlReplyHeader {
    pub h_client: u32,
    pub h_object: u32,
    pub cmd: u32,
    pub status: DecodedRmStatus,
    pub params_size: u32,
}

/// Decodes GSP/RM control RPC header (`gsp_rpc.rs` offsets `0x00..0x14`).
pub fn decode_gsp_control_reply_header(
    buf: &[u8],
) -> Result<ControlReplyHeader, ChannelAllocError> {
    let r = BufReader::new(buf, GSP_CONTROL_REPLY_MIN_BYTES)?;
    Ok(ControlReplyHeader {
        h_client: r.read_u32(0x00)?,
        h_object: r.read_u32(0x04)?,
        cmd: r.read_u32(0x08)?,
        status: decode_rm_status(r.read_u32(0x0c)?),
        params_size: r.read_u32(0x10)?,
    })
}

/// Decodes `NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN` (4 B, `ctrlc36f.h:83-85`).
pub fn decode_work_submit_token_reply(buf: &[u8]) -> Result<u32, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS)?;
    r.read_u32(0x00)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelAllocReply {
    pub gp_fifo_offset: u64,
    pub gp_fifo_entries: u32,
    pub engine_type: u32,
    pub cid: u32,
}

/// Decodes out-fields of `NV_CHANNEL_ALLOC_PARAMS` (`alloc_channel.h:296-347`).
pub fn decode_channel_alloc_reply(buf: &[u8]) -> Result<ChannelAllocReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV_CHANNEL_ALLOC_PARAMS)?;
    Ok(ChannelAllocReply {
        gp_fifo_offset: r.read_u64(offset_of!(WireNvChannelAllocParams, gp_fifo_offset))?,
        gp_fifo_entries: r.read_u32(offset_of!(WireNvChannelAllocParams, gp_fifo_entries))?,
        engine_type: r.read_u32(offset_of!(WireNvChannelAllocParams, engine_type))?,
        cid: r.read_u32(offset_of!(WireNvChannelAllocParams, cid))?,
    })
}

pub struct SubdeviceEngineList {
    pub count: usize,
    pub engines: [u32; NV2080_GPU_MAX_ENGINES_LIST_SIZE],
}

impl SubdeviceEngineList {
    pub const fn empty() -> Self {
        Self {
            count: 0,
            engines: [NV2080_ENGINE_TYPE_NULL; NV2080_GPU_MAX_ENGINES_LIST_SIZE],
        }
    }

    pub fn reset(&mut self) {
        self.count = 0;
        self.engines.fill(NV2080_ENGINE_TYPE_NULL);
    }

    pub fn as_slice(&self) -> &[u32] {
        let n = self.count.min(NV2080_GPU_MAX_ENGINES_LIST_SIZE);
        self.engines.get(..n).unwrap_or(&[])
    }
}

/// Decodes `NV2080_CTRL_GPU_GET_ENGINES_V2_PARAMS` (`ctrl2080gpu.h:766-769`) into `out`.
pub fn decode_subdevice_engines_v2_reply(
    buf: &[u8],
    out: &mut SubdeviceEngineList,
) -> Result<usize, ChannelAllocError> {
    out.reset();
    let r = BufReader::new(buf, SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS)?;
    let raw_count = r.read_u32(0x00)? as usize;
    if raw_count > NV2080_GPU_MAX_ENGINES_LIST_SIZE {
        return Err(ChannelAllocError::BadReplyCount);
    }
    let list_off = offset_of!(WireNv2080GpuGetEnginesV2Params, engine_list);
    for idx in 0..raw_count {
        let slot = out
            .engines
            .get_mut(idx)
            .ok_or(ChannelAllocError::BadReplyCount)?;
        *slot = r.read_u32(list_off + idx * 4)?;
    }
    out.count = raw_count;
    Ok(raw_count)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoPhysChannelCountReply {
    pub phys_channel_count: u32,
    pub phys_channel_count_in_use: u32,
}

/// Decodes `NV2080_CTRL_FIFO_GET_PHYSICAL_CHANNEL_COUNT_PARAMS` (`ctrl2080fifo.h:89-92`).
pub fn decode_fifo_physical_channel_count_reply(
    buf: &[u8],
) -> Result<FifoPhysChannelCountReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS)?;
    Ok(FifoPhysChannelCountReply {
        phys_channel_count: r.read_u32(0x00)?,
        phys_channel_count_in_use: r.read_u32(0x04)?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoMemInfo {
    pub aperture: u32,
    pub base: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelMemInfoReply {
    pub h_channel: u32,
    pub inst: FifoMemInfo,
    pub ramfc: FifoMemInfo,
    pub method_buf: [FifoMemInfo; NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT],
    pub method_buf_count: u32,
}

fn read_fifo_mem_info(r: &BufReader<'_>, off: usize) -> Result<FifoMemInfo, ChannelAllocError> {
    Ok(FifoMemInfo {
        aperture: r.read_u32(off + offset_of!(WireNv2080FifoMemInfo, aperture))?,
        base: r.read_u64(off + offset_of!(WireNv2080FifoMemInfo, base))?,
        size: r.read_u64(off + offset_of!(WireNv2080FifoMemInfo, size))?,
    })
}

/// Decodes `NV2080_CTRL_CMD_FIFO_GET_CHANNEL_MEM_INFO_PARAMS` (`ctrl2080fifo.h:323-326`).
pub fn decode_channel_mem_info_reply(buf: &[u8]) -> Result<ChannelMemInfoReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS)?;
    let ch_off = offset_of!(WireNv2080FifoGetChannelMemInfoParams, ch_mem_info);
    let inst = read_fifo_mem_info(&r, ch_off + offset_of!(WireNv2080FifoChannelMemInfo, inst))?;
    let ramfc = read_fifo_mem_info(&r, ch_off + offset_of!(WireNv2080FifoChannelMemInfo, ramfc))?;
    let mb_off = ch_off + offset_of!(WireNv2080FifoChannelMemInfo, method_buf);
    let mb0 = read_fifo_mem_info(&r, mb_off)?;
    let mb1 = read_fifo_mem_info(&r, mb_off + SIZE_NV2080_FIFO_MEM_INFO)?;
    let method_buf_count =
        r.read_u32(ch_off + offset_of!(WireNv2080FifoChannelMemInfo, method_buf_count))?;
    if (method_buf_count as usize) > NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT {
        return Err(ChannelAllocError::BadReplyCount);
    }
    Ok(ChannelMemInfoReply {
        h_channel: r.read_u32(0x00)?,
        inst,
        ramfc,
        method_buf: [mb0, mb1],
        method_buf_count,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoDeviceEntryReply {
    pub engine_data: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES],
    pub pbdma_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    pub pbdma_fault_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    pub num_pbdmas: u32,
    pub engine_name: [u8; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN],
}

/// Decodes one `NV2080_CTRL_FIFO_DEVICE_ENTRY` (`ctrl2080fifo.h:540-546`, 108 B).
/// Note: semantic indices inside `engine_data[]` for HW `runlist_id` are UNVERIFIED
/// from `ctrl2080fifo.h` alone, so all 18 `u32` words are preserved verbatim.
pub fn decode_fifo_device_entry(buf: &[u8]) -> Result<FifoDeviceEntryReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_DEVICE_ENTRY)?;
    let mut engine_data = [0u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES];
    for (idx, dst) in engine_data.iter_mut().enumerate() {
        *dst = r.read_u32(idx * 4)?;
    }
    let pbdma_off = offset_of!(WireNv2080FifoDeviceEntry, pbdma_ids);
    let fault_off = offset_of!(WireNv2080FifoDeviceEntry, pbdma_fault_ids);
    let pbdma_ids = [r.read_u32(pbdma_off)?, r.read_u32(pbdma_off + 4)?];
    let pbdma_fault_ids = [r.read_u32(fault_off)?, r.read_u32(fault_off + 4)?];
    let num_pbdmas = r.read_u32(offset_of!(WireNv2080FifoDeviceEntry, num_pbdmas))?;
    if (num_pbdmas as usize) > NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA {
        return Err(ChannelAllocError::BadReplyCount);
    }
    let engine_name = r.read_bytes::<NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN>(
        offset_of!(WireNv2080FifoDeviceEntry, engine_name),
    )?;
    Ok(FifoDeviceEntryReply {
        engine_data,
        pbdma_ids,
        pbdma_fault_ids,
        num_pbdmas,
        engine_name,
    })
}

/// Decodes a single entry from `NV2080_CTRL_FIFO_GET_INFO_PARAMS` reply buffer (`ctrl2080fifo.h:185-193`).
pub fn decode_fifo_get_info_entry(
    buf: &[u8],
    entry_index: usize,
) -> Result<(u32, u32), ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_GET_INFO_PARAMS)?;
    let count = r.read_u32(0x00)? as usize;
    if count > NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES {
        return Err(ChannelAllocError::BadReplyCount);
    }
    if entry_index >= count {
        return Err(ChannelAllocError::StepOutOfRange);
    }
    let off = 4 + entry_index * SIZE_NV2080_FIFO_INFO_ENTRY;
    Ok((r.read_u32(off)?, r.read_u32(off + 4)?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelReplyState {
    pub cid: Option<u16>,
    pub hw_runlist_id: Option<u16>,
    pub work_submit_token: Option<u32>,
    pub phys_channel_count: Option<u32>,
}

impl ChannelReplyState {
    pub const fn empty() -> Self {
        Self {
            cid: None,
            hw_runlist_id: None,
            work_submit_token: None,
            phys_channel_count: None,
        }
    }

    pub fn record_channel_alloc(
        &mut self,
        reply: &ChannelAllocReply,
    ) -> Result<(), ChannelAllocError> {
        let cid16 = u16::try_from(reply.cid).map_err(|_| ChannelAllocError::InvalidInput)?;
        self.cid = Some(cid16);
        Ok(())
    }

    pub fn record_work_submit_token(&mut self, token: u32) {
        self.work_submit_token = Some(token);
    }

    pub fn record_runlist_id(&mut self, runlist_id: u16) {
        self.hw_runlist_id = Some(runlist_id);
    }
}
