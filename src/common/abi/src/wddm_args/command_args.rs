/// `DXGKARG_SUBMITCOMMAND` (d3dkmddi.h) — hDevice/hContext union,
/// DmaBufferSegmentId, DmaBufferPhysicalAddress, DmaBufferSize,
/// submission offsets, private-data fields, SubmissionFenceId,
/// VidPnSourceId, FlipInterval, Flags, EngineOrdinal,
/// DmaBufferVirtualAddress, NodeOrdinal.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_submitcommand
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgSubmitCommand {
    pub device_or_context: u64,
    pub dma_buffer_segment_id: u32,
    pub _pad0: u32,
    pub dma_buffer_physical_address: u64,
    pub dma_buffer_size: u32,
    pub dma_buffer_submission_start_offset: u32,
    pub dma_buffer_submission_end_offset: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: u64,
    pub dma_buffer_private_data_size: u32,
    pub dma_buffer_private_data_start_offset: u32,
    pub dma_buffer_private_data_end_offset: u32,
    pub submission_fence_id: u32,
    pub vid_pn_source_id: u32,
    pub flip_interval: u32,
    pub flags: u32,
    pub engine_ordinal: u32,
    pub dma_buffer_virtual_address: u64,
    pub node_ordinal: u32,
    pub _pad2: u32,
}

/// `DXGKARG_RENDER` (d3dkmddi.h) — pCommand, CommandLength,
/// pDmaBuffer, DmaSize, pDmaBufferPrivateData,
/// DmaBufferPrivateDataSize, pAllocationList, AllocationListSize,
/// pPatchLocationListIn, PatchLocationListInSize,
/// pPatchLocationListOut, PatchLocationListOutSize, MultipassOffset,
/// DmaBufferSegmentId, DmaBufferPhysicalAddress. Pointer fields
/// opaque `u64` per crate convention.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_render
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgRender {
    pub command: u64,
    pub command_length: u32,
    pub _pad0: u32,
    pub dma_buffer: u64,
    pub dma_size: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: u64,
    pub dma_buffer_private_data_size: u32,
    pub _pad2: u32,
    pub allocation_list: u64,
    pub allocation_list_size: u32,
    pub _pad3: u32,
    pub patch_location_list_in: u64,
    pub patch_location_list_in_size: u32,
    pub _pad4: u32,
    pub patch_location_list_out: u64,
    pub patch_location_list_out_size: u32,
    pub multipass_offset: u32,
    pub dma_buffer_segment_id: u32,
    pub _pad5: u32,
    pub dma_buffer_physical_address: u64,
}

/// Documented-syntax prefix of `DXGKARG_CANCELCOMMAND` (d3dkmddi.h):
/// the 17 fields in the Learn syntax block, in order — hContext,
/// pDmaBuffer, DmaBufferSize, DmaBufferSubmissionStartOffset,
/// DmaBufferSubmissionEndOffset, pDmaBufferPrivateData,
/// DmaBufferPrivateDataSize, DmaBufferPrivateDataSubmissionStartOffset,
/// DmaBufferPrivateDataSubmissionEndOffset, pAllocationList,
/// AllocationListSize, pPatchLocationList, PatchLocationListSize,
/// PatchLocationListSubmissionStart, PatchLocationListSubmissionLength,
/// DmaBufferVirtualAddress, DmaBufferUmdPrivateDataSize; x64 prefix
/// size 112. This is deliberately NOT asserted as the full
/// `sizeof(DXGKARG_CANCELCOMMAND)`: the `hContext` member text
/// references a `Flags.Paging` bit-field that the syntax block omits,
/// so the Flags member's position/type — and therefore the full
/// trailing layout/total size — is UNDERIVABLE from the public pages
/// (rechecked 2026-12-14; the `DxgkDdiCancelCommand` function page
/// adds nothing). Only the documented field offsets are pinned.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_cancelcommand
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgCancelCommandPrefix {
    pub context: u64,
    pub dma_buffer: u64,
    pub dma_buffer_size: u32,
    pub dma_buffer_submission_start_offset: u32,
    pub dma_buffer_submission_end_offset: u32,
    pub _pad0: u32,
    pub dma_buffer_private_data: u64,
    pub dma_buffer_private_data_size: u32,
    pub dma_buffer_private_data_submission_start_offset: u32,
    pub dma_buffer_private_data_submission_end_offset: u32,
    pub _pad1: u32,
    pub allocation_list: u64,
    pub allocation_list_size: u32,
    pub _pad2: u32,
    pub patch_location_list: u64,
    pub patch_location_list_size: u32,
    pub patch_location_list_submission_start: u32,
    pub patch_location_list_submission_length: u32,
    pub _pad3: u32,
    pub dma_buffer_virtual_address: u64,
    pub dma_buffer_umd_private_data_size: u32,
    pub _pad4: u32,
}
