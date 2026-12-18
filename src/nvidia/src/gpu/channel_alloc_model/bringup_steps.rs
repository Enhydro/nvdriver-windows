use super::constants::{
    NV01_NULL_OBJECT, NVC6B5_ALLOCATION_PARAMETERS_VERSION_1, NVOS32_ALLOC_FLAGS_ALIGNMENT_HINT,
    NVOS32_ALLOC_FLAGS_PERSISTENT_VIDMEM, NVOS32_TYPE_DMA, NV_MEMORY_CACHED,
    NV_VASPACE_ALLOCATION_INDEX_GPU_NEW, SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS,
    SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS,
};
use super::model_types::{
    BringupOpKind, ChannelBringupPlan, MemRole, OpParamSpec, TargetEngine, TeardownOp,
    TeardownOpKind, TeardownPlan,
};
use super::params_alloc::{
    Nv0000AllocParams, Nv0080AllocParams, Nv2080AllocParams, NvChannelAllocParams,
    NvChannelGroupAllocParams, NvMemoryAllocParams, NvMemoryDescParams, NvVaSpaceAllocParams,
};
use super::params_controls::{
    encode_zero_params, Nv2080GpuPromoteCtxRequest, Nv2080GrCtxswZcullBindParams, NvGrAllocParams,
    Nva06fScheduleParams, Nvc36fWorkSubmitTokenParams, Nvc6b5AllocParams,
};
use super::reply_decoders::ChannelReplyState;
use super::status::ChannelAllocError;
use crate::gpu::submit_model::RingConfig;

impl ChannelBringupPlan {
    /// Encodes the exact C ABI parameter struct for `step_index` into `dst`.
    pub fn encode_step_params(
        &self,
        step_index: usize,
        dst: &mut [u8],
    ) -> Result<usize, ChannelAllocError> {
        let op = self
            .ops_slice()
            .get(step_index)
            .ok_or(ChannelAllocError::StepOutOfRange)?;
        match op.param_spec {
            OpParamSpec::None => Err(ChannelAllocError::StepOutOfRange),
            OpParamSpec::ClientAlloc => {
                let ascii = *b"nvdriver-km\0\0\0\0\0";
                Nv0000AllocParams {
                    h_client: self.handles.h_client,
                    process_id: self.config.process_id,
                    process_name_ascii: ascii,
                    p_os_pid_info: 0,
                }
                .encode(dst)
            }
            OpParamSpec::DeviceAlloc => Nv0080AllocParams {
                device_id: self.config.device_id,
                h_client_share: self.handles.h_client,
                h_target_client: NV01_NULL_OBJECT,
                h_target_device: NV01_NULL_OBJECT,
                flags: 0,
                va_space_size: self.config.va_size,
                va_start_internal: 0,
                va_limit_internal: 0,
                va_mode: 0,
            }
            .encode(dst),
            OpParamSpec::SubdeviceAlloc => Nv2080AllocParams {
                sub_device_id: self.config.subdevice_id,
            }
            .encode(dst),
            OpParamSpec::GetEnginesV2 => {
                encode_zero_params(SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS, dst)
            }
            OpParamSpec::GetPhysicalChannelCount => {
                encode_zero_params(SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS, dst)
            }
            OpParamSpec::GetGrContextBuffersInfo => Ok(0),
            OpParamSpec::VaSpaceAlloc => NvVaSpaceAllocParams {
                index: NV_VASPACE_ALLOCATION_INDEX_GPU_NEW,
                flags: 0,
                va_size: self.config.va_size,
                va_start_internal: 0,
                va_limit_internal: 0,
                big_page_size: self.config.big_page_size,
                va_base: 0,
                pasid: 0,
            }
            .encode(dst),
            OpParamSpec::MemoryAlloc(idx) => {
                let mem = self
                    .mem_specs_slice()
                    .get(usize::from(idx))
                    .ok_or(ChannelAllocError::StepOutOfRange)?;
                let mut p = NvMemoryAllocParams::empty();
                p.owner = self.handles.h_client;
                p.mem_type = NVOS32_TYPE_DMA;
                p.flags = NVOS32_ALLOC_FLAGS_ALIGNMENT_HINT | NVOS32_ALLOC_FLAGS_PERSISTENT_VIDMEM;
                p.attr = mem.aperture.nvos32_attr();
                p.size = mem.size_bytes;
                p.alignment = mem.alignment;
                p.offset = mem.gpu_va;
                p.h_va_space = self.handles.h_vaspace;
                p.encode(dst)
            }
            OpParamSpec::ChannelGroupAlloc => {
                let err_handle = self
                    .find_mem(MemRole::ErrorNotifier)
                    .map_or(0, |m| m.handle);
                NvChannelGroupAllocParams {
                    h_object_error: err_handle,
                    h_object_ecc_error: 0,
                    h_va_space: self.handles.h_vaspace,
                    engine_type: self.config.engine_type,
                    b_is_calling_context_vgpu_plugin: false,
                    reserved: 0,
                    reserved2: 0,
                    internal_flags: 0,
                }
                .encode(dst)
            }
            OpParamSpec::ChannelAlloc => {
                let gpfifo = self
                    .find_mem(MemRole::GpFifoRing)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                let userd = self
                    .find_mem(MemRole::Userd)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                let err = self
                    .find_mem(MemRole::ErrorNotifier)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                let mut ch = NvChannelAllocParams::empty();
                ch.h_object_error = err.handle;
                ch.gp_fifo_offset = gpfifo.gpu_va;
                ch.gp_fifo_entries = self.config.gpfifo_entries;
                ch.h_va_space = self.handles.h_vaspace;
                ch.h_userd_memory[0] = userd.handle;
                ch.userd_offset[0] = 0;
                ch.engine_type = self.config.engine_type;
                ch.sub_device_id = self.config.subdevice_id;
                ch.userd_mem = NvMemoryDescParams {
                    base: userd.gpu_va,
                    size: userd.size_bytes,
                    address_space: userd.aperture.addr_space(),
                    cache_attrib: NV_MEMORY_CACHED,
                };
                ch.error_notifier_mem = NvMemoryDescParams {
                    base: err.gpu_va,
                    size: err.size_bytes,
                    address_space: err.aperture.addr_space(),
                    cache_attrib: NV_MEMORY_CACHED,
                };
                ch.process_id = self.config.process_id;
                ch.encode(dst)
            }
            OpParamSpec::EngineObjectAlloc => match self.config.target_engine {
                TargetEngine::Copy(_) => Nvc6b5AllocParams {
                    version: NVC6B5_ALLOCATION_PARAMETERS_VERSION_1,
                    engine_type: self.config.engine_type,
                }
                .encode(dst),
                TargetEngine::Compute | TargetEngine::Graphics3D => {
                    NvGrAllocParams::new(0).encode(dst)
                }
            },
            OpParamSpec::PromoteCtx => {
                let pb = self
                    .find_mem(MemRole::PushbufferArena)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                Nv2080GpuPromoteCtxRequest {
                    engine_type: self.config.engine_type,
                    h_client: self.handles.h_client,
                    ch_id: 0,
                    h_chan_client: self.handles.h_client,
                    h_object: self.handles.h_channel,
                    h_virt_memory: pb.handle,
                    virt_address: pb.gpu_va,
                    size: pb.size_bytes,
                    entries: &[],
                }
                .encode(dst)
            }
            OpParamSpec::ZcullBind => {
                let z = self
                    .find_mem(MemRole::ZcullCtxBuffer)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                Nv2080GrCtxswZcullBindParams {
                    h_client: self.handles.h_client,
                    h_channel: self.handles.h_channel,
                    v_mem_ptr: z.gpu_va,
                    zcull_mode: 0,
                }
                .encode(dst)
            }
            OpParamSpec::GetWorkSubmitToken => Nvc36fWorkSubmitTokenParams {
                work_submit_token: 0,
            }
            .encode(dst),
            OpParamSpec::ScheduleChannel(en) | OpParamSpec::ScheduleTsg(en) => {
                Nva06fScheduleParams {
                    b_enable: en,
                    b_skip_submit: false,
                    b_skip_enable: false,
                }
                .encode(dst)
            }
        }
    }

    /// Generates clean shutdown sequence mirroring all creation/schedule steps in reverse.
    pub fn build_teardown(&self, out: &mut TeardownPlan) -> Result<usize, ChannelAllocError> {
        self.build_rollback_for_failed_step(self.op_count, out)
    }

    /// Generates exact rollback ops when step `failed_step_index` fails (`0..=self.op_count`).
    /// Steps `0..failed_step_index` succeeded; step `failed_step_index` did not allocate/enable.
    pub fn build_rollback_for_failed_step(
        &self,
        failed_step_index: usize,
        out: &mut TeardownPlan,
    ) -> Result<usize, ChannelAllocError> {
        if failed_step_index > self.op_count {
            return Err(ChannelAllocError::StepOutOfRange);
        }
        out.reset();
        let succeeded = self
            .ops_slice()
            .get(..failed_step_index)
            .ok_or(ChannelAllocError::StepOutOfRange)?;
        for op in succeeded.iter().rev() {
            match op.kind {
                BringupOpKind::ScheduleEnable => {
                    out.push(TeardownOp {
                        kind: TeardownOpKind::ScheduleDisable,
                        alloc_step_ref: op.step_index,
                        h_client: op.h_client,
                        h_parent: op.h_parent,
                        h_object: op.h_object,
                        class_or_cmd: op.class_or_cmd,
                    })?;
                }
                BringupOpKind::AllocObject => {
                    out.push(TeardownOp {
                        kind: TeardownOpKind::FreeObject,
                        alloc_step_ref: op.step_index,
                        h_client: op.h_client,
                        h_parent: op.h_parent,
                        h_object: op.h_object,
                        class_or_cmd: op.class_or_cmd,
                    })?;
                }
                BringupOpKind::ControlCall | BringupOpKind::None => {}
            }
        }
        Ok(out.len)
    }

    /// (4) Integration seam: produces `submit_model::RingConfig` from the planned
    /// VA layout plus live RM reply metadata (`cid`, `hw_runlist_id`, `work_submit_token`).
    pub fn to_ring_config(
        &self,
        replies: &ChannelReplyState,
    ) -> Result<RingConfig, ChannelAllocError> {
        let gpfifo = self
            .find_mem(MemRole::GpFifoRing)
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let pb = self
            .find_mem(MemRole::PushbufferArena)
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let sem = self
            .find_mem(MemRole::SemaphorePage)
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let chid = replies.cid.ok_or(ChannelAllocError::MissingReplyData)?;
        let runlist_id = replies
            .hw_runlist_id
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let pb_dwords = self.config.pushbuffer_bytes / 4;
        if pb_dwords < 16 {
            return Err(ChannelAllocError::InvalidInput);
        }
        Ok(RingConfig {
            chid,
            runlist_id,
            node_ordinal: self.config.node_ordinal,
            engine_ordinal: self.config.engine_ordinal,
            ring_entries: self.config.gpfifo_entries,
            gpfifo_gpu_va: gpfifo.gpu_va,
            pb_arena_gpu_va: pb.gpu_va,
            pb_arena_dwords: pb_dwords,
            sem_gpu_va: sem.gpu_va,
            fence_width: self.config.fence_width,
            host_subchannel: self.config.host_subchannel,
        })
    }
}
