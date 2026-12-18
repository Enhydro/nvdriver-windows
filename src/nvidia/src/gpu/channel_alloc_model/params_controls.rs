use super::buffers::BufWriter;
use super::constants::{
    NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES, NV2080_CTRL_GPU_PROMOTE_CONTEXT_MAX_ENTRIES,
    NV_GR_ALLOCATION_PARAMETERS_VERSION_2, SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS,
    SIZE_NV2080_FIFO_GET_INFO_PARAMS, SIZE_NV2080_FIFO_INFO_ENTRY,
    SIZE_NV2080_GPU_PROMOTE_CTX_BUFFER_ENTRY, SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS,
    SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS, SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS,
    SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS, SIZE_NVC6B5_ALLOC_PARAMS, SIZE_NV_GR_ALLOC_PARAMS,
};
use super::status::ChannelAllocError;
use super::wire_layouts::{WireNv2080FifoGetInfoParams, WireNv2080GpuPromoteCtxParams};
use core::mem::offset_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nvc6b5AllocParams {
    pub version: u32,
    pub engine_type: u32,
}

impl Nvc6b5AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NVC6B5_ALLOC_PARAMS)?;
        w.push_u32(self.version)?;
        w.push_u32(self.engine_type)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvGrAllocParams {
    pub version: u32,
    pub flags: u32,
    pub size: u32,
    pub caps: u32,
}

impl NvGrAllocParams {
    pub const fn new(flags: u32) -> Self {
        Self {
            version: NV_GR_ALLOCATION_PARAMETERS_VERSION_2,
            flags,
            size: SIZE_NV_GR_ALLOC_PARAMS as u32,
            caps: 0,
        }
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_GR_ALLOC_PARAMS)?;
        w.push_u32(self.version)?;
        w.push_u32(self.flags)?;
        w.push_u32(self.size)?;
        w.push_u32(self.caps)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nva06fScheduleParams {
    pub b_enable: bool,
    pub b_skip_submit: bool,
    pub b_skip_enable: bool,
}

impl Nva06fScheduleParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        if self.b_enable && self.b_skip_submit && self.b_skip_enable {
            return Err(ChannelAllocError::ScheduleValidation);
        }
        let mut w = BufWriter::new(dst, SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS)?;
        w.push_u8(u8::from(self.b_enable))?;
        w.push_u8(u8::from(self.b_skip_submit))?;
        w.push_u8(u8::from(self.b_skip_enable))?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nvc36fWorkSubmitTokenParams {
    pub work_submit_token: u32,
}

impl Nvc36fWorkSubmitTokenParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS)?;
        w.push_u32(self.work_submit_token)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080GpuPromoteCtxBufferEntry {
    pub gpu_phys_addr: u64,
    pub gpu_virt_addr: u64,
    pub size: u64,
    pub phys_attr: u32,
    pub buffer_id: u16,
    pub b_initialize: bool,
    pub b_nonmapped: bool,
}

impl Nv2080GpuPromoteCtxBufferEntry {
    pub const fn empty() -> Self {
        Self {
            gpu_phys_addr: 0,
            gpu_virt_addr: 0,
            size: 0,
            phys_attr: 0,
            buffer_id: 0,
            b_initialize: false,
            b_nonmapped: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080GpuPromoteCtxRequest<'a> {
    pub engine_type: u32,
    pub h_client: u32,
    pub ch_id: u32,
    pub h_chan_client: u32,
    pub h_object: u32,
    pub h_virt_memory: u32,
    pub virt_address: u64,
    pub size: u64,
    pub entries: &'a [Nv2080GpuPromoteCtxBufferEntry],
}

impl<'a> Nv2080GpuPromoteCtxRequest<'a> {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        if self.entries.len() > NV2080_CTRL_GPU_PROMOTE_CONTEXT_MAX_ENTRIES {
            return Err(ChannelAllocError::InvalidCapacity);
        }
        let mut w = BufWriter::new(dst, SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS)?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, engine_type),
            self.engine_type,
        )?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_client),
            self.h_client,
        )?;
        w.write_at_u32(offset_of!(WireNv2080GpuPromoteCtxParams, ch_id), self.ch_id)?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_chan_client),
            self.h_chan_client,
        )?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_object),
            self.h_object,
        )?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_virt_memory),
            self.h_virt_memory,
        )?;
        w.write_at_u64(
            offset_of!(WireNv2080GpuPromoteCtxParams, virt_address),
            self.virt_address,
        )?;
        w.write_at_u64(offset_of!(WireNv2080GpuPromoteCtxParams, size), self.size)?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, entry_count),
            self.entries.len() as u32,
        )?;
        let base = offset_of!(WireNv2080GpuPromoteCtxParams, promote_entry);
        for (idx, entry) in self.entries.iter().enumerate() {
            if entry.b_nonmapped && !entry.b_initialize {
                return Err(ChannelAllocError::InvalidInput);
            }
            let e_off = base + idx * SIZE_NV2080_GPU_PROMOTE_CTX_BUFFER_ENTRY;
            w.write_at_u64(e_off, entry.gpu_phys_addr)?;
            w.write_at_u64(e_off + 0x08, entry.gpu_virt_addr)?;
            w.write_at_u64(e_off + 0x10, entry.size)?;
            w.write_at_u32(e_off + 0x18, entry.phys_attr)?;
            w.write_at_u16(e_off + 0x1c, entry.buffer_id)?;
            w.write_at_u8(e_off + 0x1e, u8::from(entry.b_initialize))?;
            w.write_at_u8(e_off + 0x1f, u8::from(entry.b_nonmapped))?;
        }
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080GrCtxswZcullBindParams {
    pub h_client: u32,
    pub h_channel: u32,
    pub v_mem_ptr: u64,
    pub zcull_mode: u32,
}

impl Nv2080GrCtxswZcullBindParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS)?;
        w.push_u32(self.h_client)?;
        w.push_u32(self.h_channel)?;
        w.push_u64(self.v_mem_ptr)?;
        w.push_u32(self.zcull_mode)?;
        w.skip(4)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080FifoGetInfoRequest<'a> {
    pub indices: &'a [u32],
    pub engine_type: u32,
}

impl<'a> Nv2080FifoGetInfoRequest<'a> {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        if self.indices.len() > NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES {
            return Err(ChannelAllocError::InvalidCapacity);
        }
        let mut w = BufWriter::new(dst, SIZE_NV2080_FIFO_GET_INFO_PARAMS)?;
        w.write_at_u32(0, self.indices.len() as u32)?;
        for (idx, item) in self.indices.iter().enumerate() {
            w.write_at_u32(4 + idx * SIZE_NV2080_FIFO_INFO_ENTRY, *item)?;
        }
        w.write_at_u32(
            offset_of!(WireNv2080FifoGetInfoParams, engine_type),
            self.engine_type,
        )?;
        Ok(w.finish())
    }
}

pub fn encode_fifo_get_channel_mem_info_request(
    h_channel: u32,
    dst: &mut [u8],
) -> Result<usize, ChannelAllocError> {
    let mut w = BufWriter::new(dst, SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS)?;
    w.write_at_u32(0, h_channel)?;
    Ok(w.finish())
}

pub fn encode_zero_params(size: usize, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
    let w = BufWriter::new(dst, size)?;
    Ok(w.finish())
}
