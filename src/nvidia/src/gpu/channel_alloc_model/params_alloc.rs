use super::buffers::BufWriter;
use super::constants::{
    CC_CHAN_ALLOC_IV_SIZE_DWORD, CC_CHAN_ALLOC_NONCE_SIZE_DWORD, NVOS32_TYPE_DMA,
    NV_MAX_SUBDEVICES, SIZE_NV0000_ALLOC_PARAMS, SIZE_NV0080_ALLOC_PARAMS,
    SIZE_NV2080_ALLOC_PARAMS, SIZE_NV_CHANNEL_ALLOC_PARAMS, SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS,
    SIZE_NV_MEMORY_ALLOC_PARAMS, SIZE_NV_MEMORY_DESC_PARAMS, SIZE_NV_VASPACE_ALLOC_PARAMS,
};
use super::status::ChannelAllocError;
use super::wire_layouts::{
    WireNv0000AllocParams, WireNvChannelAllocParams, WireNvMemoryAllocParams,
    WireNvMemoryDescParams,
};
use core::mem::offset_of;

// ---------------------------------------------------------------------------
// (1) Typed Parameter Structs & Byte-Exact Encoders
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv0000AllocParams {
    pub h_client: u32,
    pub process_id: u32,
    pub process_name_ascii: [u8; 16],
    pub p_os_pid_info: u64,
}

impl Nv0000AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV0000_ALLOC_PARAMS)?;
        w.write_at_u32(offset_of!(WireNv0000AllocParams, h_client), self.h_client)?;
        w.write_at_u32(
            offset_of!(WireNv0000AllocParams, process_id),
            self.process_id,
        )?;
        w.write_at_bytes(
            offset_of!(WireNv0000AllocParams, process_name),
            &self.process_name_ascii,
        )?;
        w.write_at_u64(
            offset_of!(WireNv0000AllocParams, p_os_pid_info),
            self.p_os_pid_info,
        )?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv0080AllocParams {
    pub device_id: u32,
    pub h_client_share: u32,
    pub h_target_client: u32,
    pub h_target_device: u32,
    pub flags: u32,
    pub va_space_size: u64,
    pub va_start_internal: u64,
    pub va_limit_internal: u64,
    pub va_mode: u32,
}

impl Nv0080AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV0080_ALLOC_PARAMS)?;
        w.push_u32(self.device_id)?;
        w.push_u32(self.h_client_share)?;
        w.push_u32(self.h_target_client)?;
        w.push_u32(self.h_target_device)?;
        w.push_u32(self.flags)?;
        w.skip(4)?;
        w.push_u64(self.va_space_size)?;
        w.push_u64(self.va_start_internal)?;
        w.push_u64(self.va_limit_internal)?;
        w.push_u32(self.va_mode)?;
        w.skip(4)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080AllocParams {
    pub sub_device_id: u32,
}

impl Nv2080AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV2080_ALLOC_PARAMS)?;
        w.push_u32(self.sub_device_id)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvVaSpaceAllocParams {
    pub index: u32,
    pub flags: u32,
    pub va_size: u64,
    pub va_start_internal: u64,
    pub va_limit_internal: u64,
    pub big_page_size: u32,
    pub va_base: u64,
    pub pasid: u32,
}

impl NvVaSpaceAllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_VASPACE_ALLOC_PARAMS)?;
        w.push_u32(self.index)?;
        w.push_u32(self.flags)?;
        w.push_u64(self.va_size)?;
        w.push_u64(self.va_start_internal)?;
        w.push_u64(self.va_limit_internal)?;
        w.push_u32(self.big_page_size)?;
        w.skip(4)?;
        w.push_u64(self.va_base)?;
        w.push_u32(self.pasid)?;
        w.skip(4)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvMemoryAllocParams {
    pub owner: u32,
    pub mem_type: u32,
    pub flags: u32,
    pub width: u32,
    pub height: u32,
    pub pitch: i32,
    pub attr: u32,
    pub attr2: u32,
    pub format: u32,
    pub compr_covg: u32,
    pub zcull_covg: u32,
    pub range_lo: u64,
    pub range_hi: u64,
    pub size: u64,
    pub alignment: u64,
    pub offset: u64,
    pub limit: u64,
    pub address: u64,
    pub ctag_offset: u32,
    pub h_va_space: u32,
    pub internalflags: u32,
    pub tag: u32,
    pub numa_node: i32,
}

impl NvMemoryAllocParams {
    pub const fn empty() -> Self {
        Self {
            owner: 0,
            mem_type: NVOS32_TYPE_DMA,
            flags: 0,
            width: 0,
            height: 0,
            pitch: 0,
            attr: 0,
            attr2: 0,
            format: 0,
            compr_covg: 0,
            zcull_covg: 0,
            range_lo: 0,
            range_hi: 0,
            size: 0,
            alignment: 0,
            offset: 0,
            limit: 0,
            address: 0,
            ctag_offset: 0,
            h_va_space: 0,
            internalflags: 0,
            tag: 0,
            numa_node: -1,
        }
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_MEMORY_ALLOC_PARAMS)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, owner), self.owner)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, mem_type), self.mem_type)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, flags), self.flags)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, width), self.width)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, height), self.height)?;
        w.write_at_i32(offset_of!(WireNvMemoryAllocParams, pitch), self.pitch)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, attr), self.attr)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, attr2), self.attr2)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, format), self.format)?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, compr_covg),
            self.compr_covg,
        )?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, zcull_covg),
            self.zcull_covg,
        )?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, range_lo), self.range_lo)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, range_hi), self.range_hi)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, size), self.size)?;
        w.write_at_u64(
            offset_of!(WireNvMemoryAllocParams, alignment),
            self.alignment,
        )?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, offset), self.offset)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, limit), self.limit)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, address), self.address)?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, ctag_offset),
            self.ctag_offset,
        )?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, h_va_space),
            self.h_va_space,
        )?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, internalflags),
            self.internalflags,
        )?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, tag), self.tag)?;
        w.write_at_i32(
            offset_of!(WireNvMemoryAllocParams, numa_node),
            self.numa_node,
        )?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvChannelGroupAllocParams {
    pub h_object_error: u32,
    pub h_object_ecc_error: u32,
    pub h_va_space: u32,
    pub engine_type: u32,
    pub b_is_calling_context_vgpu_plugin: bool,
    pub reserved: u32,
    pub reserved2: u32,
    pub internal_flags: u32,
}

impl NvChannelGroupAllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS)?;
        w.push_u32(self.h_object_error)?;
        w.push_u32(self.h_object_ecc_error)?;
        w.push_u32(self.h_va_space)?;
        w.push_u32(self.engine_type)?;
        w.push_u8(u8::from(self.b_is_calling_context_vgpu_plugin))?;
        w.skip(3)?;
        w.push_u32(self.reserved)?;
        w.push_u32(self.reserved2)?;
        w.push_u32(self.internal_flags)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvMemoryDescParams {
    pub base: u64,
    pub size: u64,
    pub address_space: u32,
    pub cache_attrib: u32,
}

impl NvMemoryDescParams {
    pub const fn empty() -> Self {
        Self {
            base: 0,
            size: 0,
            address_space: 0,
            cache_attrib: 0,
        }
    }

    fn write_at(&self, w: &mut BufWriter<'_>, offset: usize) -> Result<(), ChannelAllocError> {
        w.write_at_u64(offset + offset_of!(WireNvMemoryDescParams, base), self.base)?;
        w.write_at_u64(offset + offset_of!(WireNvMemoryDescParams, size), self.size)?;
        w.write_at_u32(
            offset + offset_of!(WireNvMemoryDescParams, address_space),
            self.address_space,
        )?;
        w.write_at_u32(
            offset + offset_of!(WireNvMemoryDescParams, cache_attrib),
            self.cache_attrib,
        )?;
        Ok(())
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_MEMORY_DESC_PARAMS)?;
        self.write_at(&mut w, 0)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvChannelAllocParams {
    pub h_object_error: u32,
    pub h_object_buffer: u32,
    pub gp_fifo_offset: u64,
    pub gp_fifo_entries: u32,
    pub flags: u32,
    pub h_context_share: u32,
    pub h_va_space: u32,
    pub h_handle_va_space: u32,
    pub h_userd_memory: [u32; NV_MAX_SUBDEVICES],
    pub userd_offset: [u64; NV_MAX_SUBDEVICES],
    pub engine_type: u32,
    pub cid: u32,
    pub sub_device_id: u32,
    pub h_object_ecc_error: u32,
    pub instance_mem: NvMemoryDescParams,
    pub userd_mem: NvMemoryDescParams,
    pub ramfc_mem: NvMemoryDescParams,
    pub mthdbuf_mem: NvMemoryDescParams,
    pub h_phys_channel_group: u32,
    pub internal_flags: u32,
    pub error_notifier_mem: NvMemoryDescParams,
    pub ecc_error_notifier_mem: NvMemoryDescParams,
    pub process_id: u32,
    pub sub_process_id: u32,
    pub encrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    pub decrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    pub hmac_nonce: [u32; CC_CHAN_ALLOC_NONCE_SIZE_DWORD],
    pub tpc_config_id: u32,
}

impl NvChannelAllocParams {
    pub const fn empty() -> Self {
        Self {
            h_object_error: 0,
            h_object_buffer: 0,
            gp_fifo_offset: 0,
            gp_fifo_entries: 0,
            flags: 0,
            h_context_share: 0,
            h_va_space: 0,
            h_handle_va_space: 0,
            h_userd_memory: [0; NV_MAX_SUBDEVICES],
            userd_offset: [0; NV_MAX_SUBDEVICES],
            engine_type: 0,
            cid: 0,
            sub_device_id: 0,
            h_object_ecc_error: 0,
            instance_mem: NvMemoryDescParams::empty(),
            userd_mem: NvMemoryDescParams::empty(),
            ramfc_mem: NvMemoryDescParams::empty(),
            mthdbuf_mem: NvMemoryDescParams::empty(),
            h_phys_channel_group: 0,
            internal_flags: 0,
            error_notifier_mem: NvMemoryDescParams::empty(),
            ecc_error_notifier_mem: NvMemoryDescParams::empty(),
            process_id: 0,
            sub_process_id: 0,
            encrypt_iv: [0; CC_CHAN_ALLOC_IV_SIZE_DWORD],
            decrypt_iv: [0; CC_CHAN_ALLOC_IV_SIZE_DWORD],
            hmac_nonce: [0; CC_CHAN_ALLOC_NONCE_SIZE_DWORD],
            tpc_config_id: 0,
        }
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_CHANNEL_ALLOC_PARAMS)?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_object_error),
            self.h_object_error,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_object_buffer),
            self.h_object_buffer,
        )?;
        w.write_at_u64(
            offset_of!(WireNvChannelAllocParams, gp_fifo_offset),
            self.gp_fifo_offset,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, gp_fifo_entries),
            self.gp_fifo_entries,
        )?;
        w.write_at_u32(offset_of!(WireNvChannelAllocParams, flags), self.flags)?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_context_share),
            self.h_context_share,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_va_space),
            self.h_va_space,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_handle_va_space),
            self.h_handle_va_space,
        )?;
        let h_userd_base = offset_of!(WireNvChannelAllocParams, h_userd_memory);
        for (idx, h) in self.h_userd_memory.iter().enumerate() {
            w.write_at_u32(h_userd_base + idx * 4, *h)?;
        }
        let userd_off_base = offset_of!(WireNvChannelAllocParams, userd_offset);
        for (idx, off) in self.userd_offset.iter().enumerate() {
            w.write_at_u64(userd_off_base + idx * 8, *off)?;
        }
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, engine_type),
            self.engine_type,
        )?;
        w.write_at_u32(offset_of!(WireNvChannelAllocParams, cid), self.cid)?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, sub_device_id),
            self.sub_device_id,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_object_ecc_error),
            self.h_object_ecc_error,
        )?;
        self.instance_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, instance_mem))?;
        self.userd_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, userd_mem))?;
        self.ramfc_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, ramfc_mem))?;
        self.mthdbuf_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, mthdbuf_mem))?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_phys_channel_group),
            self.h_phys_channel_group,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, internal_flags),
            self.internal_flags,
        )?;
        self.error_notifier_mem.write_at(
            &mut w,
            offset_of!(WireNvChannelAllocParams, error_notifier_mem),
        )?;
        self.ecc_error_notifier_mem.write_at(
            &mut w,
            offset_of!(WireNvChannelAllocParams, ecc_error_notifier_mem),
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, process_id),
            self.process_id,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, sub_process_id),
            self.sub_process_id,
        )?;
        let enc_base = offset_of!(WireNvChannelAllocParams, encrypt_iv);
        for (idx, word) in self.encrypt_iv.iter().enumerate() {
            w.write_at_u32(enc_base + idx * 4, *word)?;
        }
        let dec_base = offset_of!(WireNvChannelAllocParams, decrypt_iv);
        for (idx, word) in self.decrypt_iv.iter().enumerate() {
            w.write_at_u32(dec_base + idx * 4, *word)?;
        }
        let hmac_base = offset_of!(WireNvChannelAllocParams, hmac_nonce);
        for (idx, word) in self.hmac_nonce.iter().enumerate() {
            w.write_at_u32(hmac_base + idx * 4, *word)?;
        }
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, tpc_config_id),
            self.tpc_config_id,
        )?;
        Ok(w.finish())
    }
}
