use super::constants::{
    AMPERE_CHANNEL_GPFIFO_A, FERMI_VASPACE_A, KEPLER_CHANNEL_GROUP_A, MAX_MEM_SPECS, MAX_PLAN_OPS,
    NV01_DEVICE_0, NV01_NULL_OBJECT, NV01_ROOT_CLIENT,
    NV2080_CTRL_CMD_FIFO_GET_PHYSICAL_CHANNEL_COUNT, NV2080_CTRL_CMD_GPU_GET_ENGINES_V2,
    NV2080_CTRL_CMD_GPU_PROMOTE_CTX, NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND,
    NV2080_CTRL_CMD_INTERNAL_STATIC_KGR_GET_CONTEXT_BUFFERS_INFO, NV20_SUBDEVICE_0,
    NVA06C_CTRL_CMD_GPFIFO_SCHEDULE, NVA06F_CTRL_CMD_GPFIFO_SCHEDULE,
    NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN, NV_VASPACE_BIG_PAGE_SIZE_128K,
    NV_VASPACE_BIG_PAGE_SIZE_64K, SIZE_NV0000_ALLOC_PARAMS, SIZE_NV0080_ALLOC_PARAMS,
    SIZE_NV2080_ALLOC_PARAMS, SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS,
    SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS, SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS,
    SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS, SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS,
    SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS, SIZE_NVC6B5_ALLOC_PARAMS, SIZE_NV_CHANNEL_ALLOC_PARAMS,
    SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS, SIZE_NV_GR_ALLOC_PARAMS, SIZE_NV_MEMORY_ALLOC_PARAMS,
    SIZE_NV_VASPACE_ALLOC_PARAMS,
};
use super::model_types::{
    align_up_u64, AdapterFacts, ApertureKind, BringupOp, BringupOpKind, ChannelBringupPlan,
    ChannelRequest, HandleAlloc, HandleAssignments, MemRole, MemoryObjectSpec, OpParamSpec,
    PlanConfigSnapshot, TargetEngine,
};
use super::status::ChannelAllocError;
use crate::gpu::submit_model::{
    DMA_SUBCHANNEL_MASK, GP_ENTRY_VA_LIMIT, MAX_RING_ENTRIES, USERD_SIZE_BYTES,
};

impl ChannelBringupPlan {
    pub const fn empty() -> Self {
        Self {
            config: PlanConfigSnapshot::empty(),
            handles: HandleAssignments::empty(),
            mem_specs: [MemoryObjectSpec::empty(); MAX_MEM_SPECS],
            mem_count: 0,
            ops: [BringupOp::empty(); MAX_PLAN_OPS],
            op_count: 0,
        }
    }

    pub fn reset(&mut self) {
        self.config = PlanConfigSnapshot::empty();
        self.handles = HandleAssignments::empty();
        for m in &mut self.mem_specs {
            *m = MemoryObjectSpec::empty();
        }
        self.mem_count = 0;
        for o in &mut self.ops {
            *o = BringupOp::empty();
        }
        self.op_count = 0;
    }

    pub fn ops_slice(&self) -> &[BringupOp] {
        let n = self.op_count.min(MAX_PLAN_OPS);
        self.ops.get(..n).unwrap_or(&[])
    }

    pub fn mem_specs_slice(&self) -> &[MemoryObjectSpec] {
        let n = self.mem_count.min(MAX_MEM_SPECS);
        self.mem_specs.get(..n).unwrap_or(&[])
    }

    pub fn find_mem(&self, role: MemRole) -> Option<&MemoryObjectSpec> {
        self.mem_specs_slice().iter().find(|m| m.role == role)
    }

    fn push_mem(&mut self, spec: MemoryObjectSpec) -> Result<u8, ChannelAllocError> {
        let idx = self.mem_count;
        let slot = self
            .mem_specs
            .get_mut(idx)
            .ok_or(ChannelAllocError::InvalidCapacity)?;
        *slot = spec;
        self.mem_count += 1;
        Ok(idx as u8)
    }

    fn push_op(&mut self, mut op: BringupOp) -> Result<(), ChannelAllocError> {
        let idx = self.op_count;
        let slot = self
            .ops
            .get_mut(idx)
            .ok_or(ChannelAllocError::InvalidCapacity)?;
        op.step_index = idx as u8;
        *slot = op;
        self.op_count += 1;
        Ok(())
    }

    fn push_alloc(
        &mut self,
        h_parent: u32,
        h_object: u32,
        class_id: u32,
        param_bytes_len: usize,
        param_spec: OpParamSpec,
    ) -> Result<(), ChannelAllocError> {
        self.push_op(BringupOp {
            step_index: 0,
            kind: BringupOpKind::AllocObject,
            h_client: self.handles.h_client,
            h_parent,
            h_object,
            class_or_cmd: class_id,
            param_bytes_len: param_bytes_len as u16,
            param_spec,
        })
    }

    fn push_ctrl(
        &mut self,
        h_object: u32,
        cmd: u32,
        param_bytes_len: usize,
        param_spec: OpParamSpec,
    ) -> Result<(), ChannelAllocError> {
        self.push_op(BringupOp {
            step_index: 0,
            kind: BringupOpKind::ControlCall,
            h_client: self.handles.h_client,
            h_parent: h_object,
            h_object,
            class_or_cmd: cmd,
            param_bytes_len: param_bytes_len as u16,
            param_spec,
        })
    }

    fn push_sched(
        &mut self,
        h_object: u32,
        cmd: u32,
        param_spec: OpParamSpec,
    ) -> Result<(), ChannelAllocError> {
        self.push_op(BringupOp {
            step_index: 0,
            kind: BringupOpKind::ScheduleEnable,
            h_client: self.handles.h_client,
            h_parent: h_object,
            h_object,
            class_or_cmd: cmd,
            param_bytes_len: SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS as u16,
            param_spec,
        })
    }

    /// Validates adapter + channel request and populates an ordered, deterministic
    /// GSP-RM bringup plan in-place (zero heap, bounded stack frame <= 1024 B).
    pub fn build(
        &mut self,
        facts: &AdapterFacts,
        req: &ChannelRequest,
    ) -> Result<(), ChannelAllocError> {
        self.reset();

        if facts.vram_bytes == 0 {
            return Err(ChannelAllocError::ZeroVram);
        }
        if facts.small_page_size != 4096
            || (facts.big_page_size != NV_VASPACE_BIG_PAGE_SIZE_64K
                && facts.big_page_size != NV_VASPACE_BIG_PAGE_SIZE_128K)
        {
            return Err(ChannelAllocError::InvalidPageSize);
        }
        if facts.va_size == 0 || facts.va_size > GP_ENTRY_VA_LIMIT {
            return Err(ChannelAllocError::VaRangeOverflow);
        }
        if !facts.engines.supports(req.target_engine) {
            return Err(ChannelAllocError::InvalidEngineMask);
        }
        if req.gpfifo_entries < 2
            || (req.gpfifo_entries as usize) > MAX_RING_ENTRIES
            || !req.gpfifo_entries.is_power_of_two()
        {
            return Err(ChannelAllocError::InvalidCapacity);
        }
        if req.pushbuffer_bytes < 4096 || (req.pushbuffer_bytes & 4095) != 0 {
            return Err(ChannelAllocError::InvalidInput);
        }
        if u32::from(req.host_subchannel) > DMA_SUBCHANNEL_MASK {
            return Err(ChannelAllocError::InvalidInput);
        }
        if (req.va_alloc_base & 4095) != 0 || req.va_alloc_base == 0 {
            return Err(ChannelAllocError::VaRangeOverflow);
        }

        let engine_type = req.target_engine.nv2080_engine_type()?;
        let mut halloc = HandleAlloc::new(req.handle_seed)?;

        let (h_client, owns_client) = match req.existing_client {
            Some(c) if c != 0 => (c, false),
            Some(_) => return Err(ChannelAllocError::InvalidInput),
            None => (halloc.alloc()?, true),
        };
        let h_device = halloc.alloc()?;
        let h_subdevice = halloc.alloc()?;
        let h_vaspace = halloc.alloc()?;

        let ring_aperture = if req.prefer_sysmem_ring {
            ApertureKind::SysmemCoherent
        } else {
            ApertureKind::Vidmem
        };

        let mut va_cursor = req.va_alloc_base;
        let va_end = facts.va_size;
        let mut alloc_mem = |role: MemRole,
                             size_bytes: u64,
                             alignment: u64,
                             aperture: ApertureKind,
                             out: &mut Self|
         -> Result<(u8, u32), ChannelAllocError> {
            let aligned =
                align_up_u64(va_cursor, alignment).ok_or(ChannelAllocError::VaRangeOverflow)?;
            let next = aligned
                .checked_add(size_bytes)
                .ok_or(ChannelAllocError::VaRangeOverflow)?;
            if next > va_end || next > GP_ENTRY_VA_LIMIT {
                return Err(ChannelAllocError::VaRangeOverflow);
            }
            va_cursor = next;
            let handle = halloc.alloc()?;
            let idx = out.push_mem(MemoryObjectSpec {
                role,
                handle,
                aperture,
                size_bytes,
                alignment,
                gpu_va: aligned,
            })?;
            Ok((idx, handle))
        };

        let gpfifo_bytes = u64::from(req.gpfifo_entries) * 8;
        let page_sz = u64::from(facts.small_page_size);
        let gpfifo_alloc_bytes =
            align_up_u64(gpfifo_bytes, page_sz).ok_or(ChannelAllocError::VaRangeOverflow)?;
        let userd_alloc_bytes = align_up_u64(USERD_SIZE_BYTES as u64, page_sz)
            .ok_or(ChannelAllocError::VaRangeOverflow)?;

        let (idx_gpfifo, _) = alloc_mem(
            MemRole::GpFifoRing,
            gpfifo_alloc_bytes,
            page_sz,
            ring_aperture,
            self,
        )?;
        let (idx_userd, _) = alloc_mem(
            MemRole::Userd,
            userd_alloc_bytes,
            page_sz,
            ring_aperture,
            self,
        )?;
        let (idx_pb, _) = alloc_mem(
            MemRole::PushbufferArena,
            u64::from(req.pushbuffer_bytes),
            page_sz,
            ring_aperture,
            self,
        )?;
        let (idx_sem, _) = alloc_mem(
            MemRole::SemaphorePage,
            page_sz,
            page_sz,
            ApertureKind::SysmemCoherent,
            self,
        )?;
        let (idx_err, _) = alloc_mem(
            MemRole::ErrorNotifier,
            page_sz,
            page_sz,
            ApertureKind::SysmemCoherent,
            self,
        )?;
        let mut opt_idx_zcull: Option<u8> = None;
        if req.target_engine.needs_zcull_bind() {
            let (idx_z, _) = alloc_mem(
                MemRole::ZcullCtxBuffer,
                page_sz,
                page_sz,
                ring_aperture,
                self,
            )?;
            opt_idx_zcull = Some(idx_z);
        }

        let h_tsg = halloc.alloc()?;
        let h_channel = halloc.alloc()?;
        let h_engine = halloc.alloc()?;

        self.config = PlanConfigSnapshot {
            target_engine: req.target_engine,
            engine_type,
            process_id: req.process_id,
            device_id: facts.device_id,
            subdevice_id: facts.subdevice_id,
            va_size: facts.va_size,
            big_page_size: facts.big_page_size,
            gpfifo_entries: req.gpfifo_entries,
            pushbuffer_bytes: req.pushbuffer_bytes,
            fence_width: req.fence_width,
            node_ordinal: req.node_ordinal,
            engine_ordinal: req.engine_ordinal,
            host_subchannel: req.host_subchannel,
        };
        self.handles = HandleAssignments {
            h_client,
            owns_client,
            h_device,
            h_subdevice,
            h_vaspace,
            h_tsg,
            h_channel,
            h_engine,
        };

        // 1. Root client
        if owns_client {
            self.push_alloc(
                NV01_NULL_OBJECT,
                h_client,
                NV01_ROOT_CLIENT,
                SIZE_NV0000_ALLOC_PARAMS,
                OpParamSpec::ClientAlloc,
            )?;
        }
        // 2. Device + 3. Subdevice
        self.push_alloc(
            h_client,
            h_device,
            NV01_DEVICE_0,
            SIZE_NV0080_ALLOC_PARAMS,
            OpParamSpec::DeviceAlloc,
        )?;
        self.push_alloc(
            h_device,
            h_subdevice,
            NV20_SUBDEVICE_0,
            SIZE_NV2080_ALLOC_PARAMS,
            OpParamSpec::SubdeviceAlloc,
        )?;
        // 4. Discovery / FIFO capability queries
        self.push_ctrl(
            h_subdevice,
            NV2080_CTRL_CMD_GPU_GET_ENGINES_V2,
            SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS,
            OpParamSpec::GetEnginesV2,
        )?;
        self.push_ctrl(
            h_subdevice,
            NV2080_CTRL_CMD_FIFO_GET_PHYSICAL_CHANNEL_COUNT,
            SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS,
            OpParamSpec::GetPhysicalChannelCount,
        )?;
        if req.target_engine.needs_gr_ctx_init() {
            // Query GR context buffer requirements before GR channel/engine activation.
            self.push_ctrl(
                h_subdevice,
                NV2080_CTRL_CMD_INTERNAL_STATIC_KGR_GET_CONTEXT_BUFFERS_INFO,
                0,
                OpParamSpec::GetGrContextBuffersInfo,
            )?;
        }
        // 5. VA space under Device
        self.push_alloc(
            h_device,
            h_vaspace,
            FERMI_VASPACE_A,
            SIZE_NV_VASPACE_ALLOC_PARAMS,
            OpParamSpec::VaSpaceAlloc,
        )?;
        // 6. Backing memory objects under Device
        for idx in [idx_gpfifo, idx_userd, idx_pb, idx_sem, idx_err] {
            let mem = self
                .mem_specs
                .get(usize::from(idx))
                .ok_or(ChannelAllocError::InvalidCapacity)?;
            self.push_alloc(
                h_device,
                mem.handle,
                mem.aperture.memory_class_id(),
                SIZE_NV_MEMORY_ALLOC_PARAMS,
                OpParamSpec::MemoryAlloc(idx),
            )?;
        }
        if let Some(idx_z) = opt_idx_zcull {
            let mem = self
                .mem_specs
                .get(usize::from(idx_z))
                .ok_or(ChannelAllocError::InvalidCapacity)?;
            self.push_alloc(
                h_device,
                mem.handle,
                mem.aperture.memory_class_id(),
                SIZE_NV_MEMORY_ALLOC_PARAMS,
                OpParamSpec::MemoryAlloc(idx_z),
            )?;
        }
        // 7. TSG (`KEPLER_CHANNEL_GROUP_A`) under Device
        self.push_alloc(
            h_device,
            h_tsg,
            KEPLER_CHANNEL_GROUP_A,
            SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS,
            OpParamSpec::ChannelGroupAlloc,
        )?;
        // 8. GPFIFO Channel (`AMPERE_CHANNEL_GPFIFO_A`) under TSG
        self.push_alloc(
            h_tsg,
            h_channel,
            AMPERE_CHANNEL_GPFIFO_A,
            SIZE_NV_CHANNEL_ALLOC_PARAMS,
            OpParamSpec::ChannelAlloc,
        )?;
        // 9. Engine class object (`C6B5` / `C6C0` / `C697`) under Channel
        let engine_class = req.target_engine.engine_class_id();
        let engine_param_len = match req.target_engine {
            TargetEngine::Copy(_) => SIZE_NVC6B5_ALLOC_PARAMS,
            TargetEngine::Compute | TargetEngine::Graphics3D => SIZE_NV_GR_ALLOC_PARAMS,
        };
        self.push_alloc(
            h_channel,
            h_engine,
            engine_class,
            engine_param_len,
            OpParamSpec::EngineObjectAlloc,
        )?;
        // 10. GR virtual-context promote (+ zcull bind for 3D) before scheduling
        if req.target_engine.needs_gr_ctx_init() {
            self.push_ctrl(
                h_subdevice,
                NV2080_CTRL_CMD_GPU_PROMOTE_CTX,
                SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS,
                OpParamSpec::PromoteCtx,
            )?;
        }
        if req.target_engine.needs_zcull_bind() {
            self.push_ctrl(
                h_subdevice,
                NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND,
                SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS,
                OpParamSpec::ZcullBind,
            )?;
        }
        // 11. Fetch work-submit token (`C36F_0108`), then enable Channel & TSG scheduling
        self.push_ctrl(
            h_channel,
            NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN,
            SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS,
            OpParamSpec::GetWorkSubmitToken,
        )?;
        self.push_sched(
            h_channel,
            NVA06F_CTRL_CMD_GPFIFO_SCHEDULE,
            OpParamSpec::ScheduleChannel(true),
        )?;
        self.push_sched(
            h_tsg,
            NVA06C_CTRL_CMD_GPFIFO_SCHEDULE,
            OpParamSpec::ScheduleTsg(true),
        )?;

        Ok(())
    }
}
