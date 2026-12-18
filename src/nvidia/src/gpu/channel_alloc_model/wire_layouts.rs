use super::constants::{
    CC_CHAN_ALLOC_IV_SIZE_DWORD, CC_CHAN_ALLOC_NONCE_SIZE_DWORD,
    NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT,
    NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES,
    NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN,
    NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA, NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES,
    NV2080_CTRL_GPU_PROMOTE_CONTEXT_MAX_ENTRIES, NV2080_GPU_MAX_ENGINES_LIST_SIZE,
    NV_MAX_SUBDEVICES, NV_PROC_NAME_MAX_LENGTH, SIZE_NV0000_ALLOC_PARAMS, SIZE_NV0080_ALLOC_PARAMS,
    SIZE_NV2080_ALLOC_PARAMS, SIZE_NV2080_FIFO_CHANNEL_MEM_INFO, SIZE_NV2080_FIFO_DEVICE_ENTRY,
    SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS, SIZE_NV2080_FIFO_GET_INFO_PARAMS,
    SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS, SIZE_NV2080_FIFO_INFO_ENTRY,
    SIZE_NV2080_FIFO_MEM_INFO, SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS,
    SIZE_NV2080_GPU_PROMOTE_CTX_BUFFER_ENTRY, SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS,
    SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS, SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS,
    SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS, SIZE_NVC6B5_ALLOC_PARAMS, SIZE_NV_CHANNEL_ALLOC_PARAMS,
    SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS, SIZE_NV_GR_ALLOC_PARAMS, SIZE_NV_MEMORY_ALLOC_PARAMS,
    SIZE_NV_MEMORY_DESC_PARAMS, SIZE_NV_VASPACE_ALLOC_PARAMS,
};
use core::mem::{offset_of, size_of};

// ---------------------------------------------------------------------------
// Compile-Time Wire Layout Witness Types (`#[repr(C)]`) + `offset_of!` Proofs
// ---------------------------------------------------------------------------
#[repr(C)]
pub(super) struct WireNv0000AllocParams {
    pub(super) h_client: u32,
    pub(super) process_id: u32,
    pub(super) process_name: [u8; NV_PROC_NAME_MAX_LENGTH],
    pub(super) _pad0: [u8; 4],
    pub(super) p_os_pid_info: u64,
}
const _: () = assert!(size_of::<WireNv0000AllocParams>() == SIZE_NV0000_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNv0000AllocParams, h_client) == 0x00);
const _: () = assert!(offset_of!(WireNv0000AllocParams, process_id) == 0x04);
const _: () = assert!(offset_of!(WireNv0000AllocParams, process_name) == 0x08);
const _: () = assert!(offset_of!(WireNv0000AllocParams, p_os_pid_info) == 0x70);

#[repr(C)]
pub(super) struct WireNv0080AllocParams {
    pub(super) device_id: u32,
    pub(super) h_client_share: u32,
    pub(super) h_target_client: u32,
    pub(super) h_target_device: u32,
    pub(super) flags: u32,
    pub(super) _pad0: u32,
    pub(super) va_space_size: u64,
    pub(super) va_start_internal: u64,
    pub(super) va_limit_internal: u64,
    pub(super) va_mode: u32,
    pub(super) _pad1: u32,
}
const _: () = assert!(size_of::<WireNv0080AllocParams>() == SIZE_NV0080_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNv0080AllocParams, flags) == 0x10);
const _: () = assert!(offset_of!(WireNv0080AllocParams, va_space_size) == 0x18);
const _: () = assert!(offset_of!(WireNv0080AllocParams, va_mode) == 0x30);

#[repr(C)]
pub(super) struct WireNv2080AllocParams {
    pub(super) sub_device_id: u32,
}
const _: () = assert!(size_of::<WireNv2080AllocParams>() == SIZE_NV2080_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNv2080AllocParams, sub_device_id) == 0x00);

#[repr(C)]
pub(super) struct WireNvVaSpaceAllocParams {
    pub(super) index: u32,
    pub(super) flags: u32,
    pub(super) va_size: u64,
    pub(super) va_start_internal: u64,
    pub(super) va_limit_internal: u64,
    pub(super) big_page_size: u32,
    pub(super) _pad0: u32,
    pub(super) va_base: u64,
    pub(super) pasid: u32,
    pub(super) _pad1: u32,
}
const _: () = assert!(size_of::<WireNvVaSpaceAllocParams>() == SIZE_NV_VASPACE_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, va_size) == 0x08);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, big_page_size) == 0x20);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, va_base) == 0x28);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, pasid) == 0x30);

#[repr(C)]
pub(super) struct WireNvMemoryAllocParams {
    pub(super) owner: u32,
    pub(super) mem_type: u32,
    pub(super) flags: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pitch: i32,
    pub(super) attr: u32,
    pub(super) attr2: u32,
    pub(super) format: u32,
    pub(super) compr_covg: u32,
    pub(super) zcull_covg: u32,
    pub(super) _pad0: u32,
    pub(super) range_lo: u64,
    pub(super) range_hi: u64,
    pub(super) size: u64,
    pub(super) alignment: u64,
    pub(super) offset: u64,
    pub(super) limit: u64,
    pub(super) address: u64,
    pub(super) ctag_offset: u32,
    pub(super) h_va_space: u32,
    pub(super) internalflags: u32,
    pub(super) tag: u32,
    pub(super) numa_node: i32,
    pub(super) _pad1: u32,
}
const _: () = assert!(size_of::<WireNvMemoryAllocParams>() == SIZE_NV_MEMORY_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, zcull_covg) == 0x28);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, range_lo) == 0x30);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, size) == 0x40);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, alignment) == 0x48);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, offset) == 0x50);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, ctag_offset) == 0x68);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, numa_node) == 0x78);

#[repr(C)]
pub(super) struct WireNvChannelGroupAllocParams {
    pub(super) h_object_error: u32,
    pub(super) h_object_ecc_error: u32,
    pub(super) h_va_space: u32,
    pub(super) engine_type: u32,
    pub(super) b_is_calling_context_vgpu_plugin: u8,
    pub(super) _pad0: [u8; 3],
    pub(super) reserved: u32,
    pub(super) reserved2: u32,
    pub(super) internal_flags: u32,
}
type WCg = WireNvChannelGroupAllocParams;
const _: () = assert!(size_of::<WCg>() == SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvChannelGroupAllocParams, engine_type) == 0x0c);
const _: () = assert!(
    offset_of!(
        WireNvChannelGroupAllocParams,
        b_is_calling_context_vgpu_plugin
    ) == 0x10
);
const _: () = assert!(offset_of!(WireNvChannelGroupAllocParams, reserved) == 0x14);
const _: () = assert!(offset_of!(WireNvChannelGroupAllocParams, internal_flags) == 0x1c);

#[repr(C)]
pub(super) struct WireNvMemoryDescParams {
    pub(super) base: u64,
    pub(super) size: u64,
    pub(super) address_space: u32,
    pub(super) cache_attrib: u32,
}
const _: () = assert!(size_of::<WireNvMemoryDescParams>() == SIZE_NV_MEMORY_DESC_PARAMS);
const _: () = assert!(offset_of!(WireNvMemoryDescParams, size) == 0x08);
const _: () = assert!(offset_of!(WireNvMemoryDescParams, address_space) == 0x10);
const _: () = assert!(offset_of!(WireNvMemoryDescParams, cache_attrib) == 0x14);

#[repr(C)]
pub(super) struct WireNvChannelAllocParams {
    pub(super) h_object_error: u32,
    pub(super) h_object_buffer: u32,
    pub(super) gp_fifo_offset: u64,
    pub(super) gp_fifo_entries: u32,
    pub(super) flags: u32,
    pub(super) h_context_share: u32,
    pub(super) h_va_space: u32,
    pub(super) h_handle_va_space: u32,
    pub(super) h_userd_memory: [u32; NV_MAX_SUBDEVICES],
    pub(super) _pad0: u32,
    pub(super) userd_offset: [u64; NV_MAX_SUBDEVICES],
    pub(super) engine_type: u32,
    pub(super) cid: u32,
    pub(super) sub_device_id: u32,
    pub(super) h_object_ecc_error: u32,
    pub(super) instance_mem: WireNvMemoryDescParams,
    pub(super) userd_mem: WireNvMemoryDescParams,
    pub(super) ramfc_mem: WireNvMemoryDescParams,
    pub(super) mthdbuf_mem: WireNvMemoryDescParams,
    pub(super) h_phys_channel_group: u32,
    pub(super) internal_flags: u32,
    pub(super) error_notifier_mem: WireNvMemoryDescParams,
    pub(super) ecc_error_notifier_mem: WireNvMemoryDescParams,
    pub(super) process_id: u32,
    pub(super) sub_process_id: u32,
    pub(super) encrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    pub(super) decrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    pub(super) hmac_nonce: [u32; CC_CHAN_ALLOC_NONCE_SIZE_DWORD],
    pub(super) tpc_config_id: u32,
    pub(super) _pad1: u32,
}
const _: () = assert!(size_of::<WireNvChannelAllocParams>() == SIZE_NV_CHANNEL_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, gp_fifo_offset) == 0x08);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, gp_fifo_entries) == 0x10);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, h_userd_memory) == 0x24);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, userd_offset) == 0x48);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, engine_type) == 0x88);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, cid) == 0x8c);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, instance_mem) == 0x98);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, userd_mem) == 0xb0);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, ramfc_mem) == 0xc8);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, mthdbuf_mem) == 0xe0);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, h_phys_channel_group) == 0xf8);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, internal_flags) == 0xfc);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, error_notifier_mem) == 0x100);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, ecc_error_notifier_mem) == 0x118);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, process_id) == 0x130);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, hmac_nonce) == 0x150);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, tpc_config_id) == 0x170);

#[repr(C)]
pub(super) struct WireNvc6b5AllocParams {
    pub(super) version: u32,
    pub(super) engine_type: u32,
}
const _: () = assert!(size_of::<WireNvc6b5AllocParams>() == SIZE_NVC6B5_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvc6b5AllocParams, engine_type) == 0x04);

#[repr(C)]
pub(super) struct WireNvGrAllocParams {
    pub(super) version: u32,
    pub(super) flags: u32,
    pub(super) size: u32,
    pub(super) caps: u32,
}
const _: () = assert!(size_of::<WireNvGrAllocParams>() == SIZE_NV_GR_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvGrAllocParams, size) == 0x08);
const _: () = assert!(offset_of!(WireNvGrAllocParams, caps) == 0x0c);

#[repr(C)]
pub(super) struct WireNva06fScheduleParams {
    pub(super) b_enable: u8,
    pub(super) b_skip_submit: u8,
    pub(super) b_skip_enable: u8,
}
const _: () = assert!(size_of::<WireNva06fScheduleParams>() == SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS);

#[repr(C)]
pub(super) struct WireNvc36fWorkSubmitTokenParams {
    pub(super) work_submit_token: u32,
}
type WTok = WireNvc36fWorkSubmitTokenParams;
const _: () = assert!(size_of::<WTok>() == SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS);

#[repr(C)]
pub(super) struct WireNv2080GpuGetEnginesV2Params {
    pub(super) engine_count: u32,
    pub(super) engine_list: [u32; NV2080_GPU_MAX_ENGINES_LIST_SIZE],
}
type WEng = WireNv2080GpuGetEnginesV2Params;
const _: () = assert!(size_of::<WEng>() == SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS);
const _: () = assert!(offset_of!(WireNv2080GpuGetEnginesV2Params, engine_list) == 0x04);

#[repr(C)]
pub(super) struct WireNv2080FifoGetPhysChCountParams {
    pub(super) phys_channel_count: u32,
    pub(super) phys_channel_count_in_use: u32,
}
const _: () = assert!(
    size_of::<WireNv2080FifoGetPhysChCountParams>() == SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS
);

#[repr(C)]
pub(super) struct WireNv2080FifoInfoEntry {
    pub(super) index: u32,
    pub(super) data: u32,
}
const _: () = assert!(size_of::<WireNv2080FifoInfoEntry>() == SIZE_NV2080_FIFO_INFO_ENTRY);

#[repr(C)]
pub(super) struct WireNv2080FifoGetInfoParams {
    pub(super) fifo_info_tbl_size: u32,
    pub(super) fifo_info_tbl: [WireNv2080FifoInfoEntry; NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES],
    pub(super) engine_type: u32,
}
const _: () = assert!(size_of::<WireNv2080FifoGetInfoParams>() == SIZE_NV2080_FIFO_GET_INFO_PARAMS);
const _: () = assert!(offset_of!(WireNv2080FifoGetInfoParams, engine_type) == 0x804);

#[repr(C)]
pub(super) struct WireNv2080FifoMemInfo {
    pub(super) aperture: u32,
    pub(super) _pad0: u32,
    pub(super) base: u64,
    pub(super) size: u64,
}
const _: () = assert!(size_of::<WireNv2080FifoMemInfo>() == SIZE_NV2080_FIFO_MEM_INFO);
const _: () = assert!(offset_of!(WireNv2080FifoMemInfo, base) == 0x08);
const _: () = assert!(offset_of!(WireNv2080FifoMemInfo, size) == 0x10);

#[repr(C)]
pub(super) struct WireNv2080FifoChannelMemInfo {
    pub(super) inst: WireNv2080FifoMemInfo,
    pub(super) ramfc: WireNv2080FifoMemInfo,
    pub(super) method_buf: [WireNv2080FifoMemInfo; NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT],
    pub(super) method_buf_count: u32,
    pub(super) _pad0: u32,
}
type WCmi = WireNv2080FifoChannelMemInfo;
const _: () = assert!(size_of::<WCmi>() == SIZE_NV2080_FIFO_CHANNEL_MEM_INFO);
const _: () = assert!(offset_of!(WireNv2080FifoChannelMemInfo, ramfc) == 0x18);
const _: () = assert!(offset_of!(WireNv2080FifoChannelMemInfo, method_buf) == 0x30);
const _: () = assert!(offset_of!(WireNv2080FifoChannelMemInfo, method_buf_count) == 0x60);

#[repr(C)]
pub(super) struct WireNv2080FifoGetChannelMemInfoParams {
    pub(super) h_channel: u32,
    pub(super) _pad0: u32,
    pub(super) ch_mem_info: WireNv2080FifoChannelMemInfo,
}
const _: () = assert!(
    size_of::<WireNv2080FifoGetChannelMemInfoParams>()
        == SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS
);
const _: () = assert!(offset_of!(WireNv2080FifoGetChannelMemInfoParams, ch_mem_info) == 0x08);

#[repr(C)]
pub(super) struct WireNv2080FifoDeviceEntry {
    pub(super) engine_data: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES],
    pub(super) pbdma_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    pub(super) pbdma_fault_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    pub(super) num_pbdmas: u32,
    pub(super) engine_name: [u8; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN],
}
const _: () = assert!(size_of::<WireNv2080FifoDeviceEntry>() == SIZE_NV2080_FIFO_DEVICE_ENTRY);
const _: () = assert!(offset_of!(WireNv2080FifoDeviceEntry, pbdma_ids) == 0x48);
const _: () = assert!(offset_of!(WireNv2080FifoDeviceEntry, num_pbdmas) == 0x58);
const _: () = assert!(offset_of!(WireNv2080FifoDeviceEntry, engine_name) == 0x5c);

#[repr(C)]
pub(super) struct WireNv2080GpuPromoteCtxBufferEntry {
    pub(super) gpu_phys_addr: u64,
    pub(super) gpu_virt_addr: u64,
    pub(super) size: u64,
    pub(super) phys_attr: u32,
    pub(super) buffer_id: u16,
    pub(super) b_initialize: u8,
    pub(super) b_nonmapped: u8,
}
const _: () = assert!(
    size_of::<WireNv2080GpuPromoteCtxBufferEntry>() == SIZE_NV2080_GPU_PROMOTE_CTX_BUFFER_ENTRY
);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxBufferEntry, phys_attr) == 0x18);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxBufferEntry, buffer_id) == 0x1c);

#[repr(C)]
pub(super) struct WireNv2080GpuPromoteCtxParams {
    pub(super) engine_type: u32,
    pub(super) h_client: u32,
    pub(super) ch_id: u32,
    pub(super) h_chan_client: u32,
    pub(super) h_object: u32,
    pub(super) h_virt_memory: u32,
    pub(super) virt_address: u64,
    pub(super) size: u64,
    pub(super) entry_count: u32,
    pub(super) _pad0: u32,
    pub(super) promote_entry:
        [WireNv2080GpuPromoteCtxBufferEntry; NV2080_CTRL_GPU_PROMOTE_CONTEXT_MAX_ENTRIES],
}
type WPrm = WireNv2080GpuPromoteCtxParams;
const _: () = assert!(size_of::<WPrm>() == SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxParams, virt_address) == 0x18);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxParams, entry_count) == 0x28);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxParams, promote_entry) == 0x30);

#[repr(C)]
pub(super) struct WireNv2080GrCtxswZcullBindParams {
    pub(super) h_client: u32,
    pub(super) h_channel: u32,
    pub(super) v_mem_ptr: u64,
    pub(super) zcull_mode: u32,
    pub(super) _pad0: u32,
}
const _: () = assert!(
    size_of::<WireNv2080GrCtxswZcullBindParams>() == SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS
);
const _: () = assert!(offset_of!(WireNv2080GrCtxswZcullBindParams, v_mem_ptr) == 0x08);
const _: () = assert!(offset_of!(WireNv2080GrCtxswZcullBindParams, zcull_mode) == 0x10);
