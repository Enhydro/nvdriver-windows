use super::*;
use crate::gpu::submit_model::{
    ContextRingModel, SubmitPlan, NV_VF_DOORBELL_BAR0_OFFSET, USERD_GP_PUT_OFFSET,
};
use core::mem::{offset_of, size_of};

fn ga10x_facts() -> AdapterFacts {
    AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 8 * 1024 * 1024 * 1024,
        small_page_size: 4096,
        big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    }
}

fn default_req(engine: TargetEngine) -> ChannelRequest {
    ChannelRequest {
        target_engine: engine,
        handle_seed: 0xC100_0001,
        existing_client: None,
        process_id: 0x1234,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 64,
        pushbuffer_bytes: 65_536,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 0,
        engine_ordinal: 0,
        host_subchannel: 0,
    }
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    let mut b = [0u8; 4];
    b.copy_from_slice(&buf[off..off + 4]);
    u32::from_le_bytes(b)
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&buf[off..off + 8]);
    u64::from_le_bytes(b)
}

#[test]
fn test_wire_size_and_offset_proofs() {
    assert_eq!(size_of::<WireNv0000AllocParams>(), 0x78);
    assert_eq!(offset_of!(WireNv0000AllocParams, p_os_pid_info), 0x70);
    assert_eq!(size_of::<WireNv0080AllocParams>(), 0x38);
    assert_eq!(offset_of!(WireNv0080AllocParams, va_space_size), 0x18);
    assert_eq!(size_of::<WireNv2080AllocParams>(), 0x04);
    assert_eq!(size_of::<WireNvVaSpaceAllocParams>(), 0x38);
    assert_eq!(offset_of!(WireNvVaSpaceAllocParams, big_page_size), 0x20);
    assert_eq!(offset_of!(WireNvVaSpaceAllocParams, va_base), 0x28);
    assert_eq!(size_of::<WireNvMemoryAllocParams>(), 0x80);
    assert_eq!(offset_of!(WireNvMemoryAllocParams, range_lo), 0x30);
    assert_eq!(offset_of!(WireNvMemoryAllocParams, size), 0x40);
    assert_eq!(size_of::<WireNvChannelGroupAllocParams>(), 0x20);
    assert_eq!(size_of::<WireNvChannelAllocParams>(), 0x178);
    assert_eq!(offset_of!(WireNvChannelAllocParams, gp_fifo_offset), 0x08);
    assert_eq!(offset_of!(WireNvChannelAllocParams, userd_offset), 0x48);
    assert_eq!(offset_of!(WireNvChannelAllocParams, cid), 0x8c);
    assert_eq!(offset_of!(WireNvChannelAllocParams, instance_mem), 0x98);
    assert_eq!(offset_of!(WireNvChannelAllocParams, userd_mem), 0xb0);
    assert_eq!(offset_of!(WireNvChannelAllocParams, ramfc_mem), 0xc8);
    assert_eq!(offset_of!(WireNvChannelAllocParams, mthdbuf_mem), 0xe0);
    assert_eq!(offset_of!(WireNvChannelAllocParams, internal_flags), 0xfc);
    assert_eq!(offset_of!(WireNvChannelAllocParams, tpc_config_id), 0x170);
    assert_eq!(size_of::<WireNv2080GpuPromoteCtxParams>(), 0x230);
    assert_eq!(size_of::<WireNv2080GrCtxswZcullBindParams>(), 0x18);
    assert_eq!(size_of::<WireNv2080FifoGetInfoParams>(), 0x808);
    assert_eq!(size_of::<WireNv2080FifoGetChannelMemInfoParams>(), 0x70);
    assert_eq!(size_of::<WireNv2080FifoDeviceEntry>(), 0x6c);
}

#[test]
fn test_byte_exact_encoders() {
    let mut buf = [0xAAu8; 600];

    let mut ch = NvChannelAllocParams::empty();
    ch.h_object_error = 0x11;
    ch.gp_fifo_offset = 0x0001_0000_2000;
    ch.gp_fifo_entries = 128;
    ch.h_va_space = 0x22;
    ch.h_userd_memory[0] = 0x33;
    ch.userd_offset[0] = 0x400;
    ch.engine_type = NV2080_ENGINE_TYPE_COPY0;
    ch.userd_mem = NvMemoryDescParams {
        base: 0x0001_0000_3000,
        size: 4096,
        address_space: ADDR_SYSMEM,
        cache_attrib: NV_MEMORY_CACHED,
    };
    ch.process_id = 0x5678;
    let n = ch.encode(&mut buf).unwrap();
    assert_eq!(n, SIZE_NV_CHANNEL_ALLOC_PARAMS);
    assert_eq!(read_u32_le(&buf, 0x00), 0x11);
    assert_eq!(read_u64_le(&buf, 0x08), 0x0001_0000_2000);
    assert_eq!(read_u32_le(&buf, 0x10), 128);
    assert_eq!(read_u32_le(&buf, 0x24), 0x33);
    assert_eq!(read_u64_le(&buf, 0x48), 0x400);
    assert_eq!(read_u32_le(&buf, 0x88), NV2080_ENGINE_TYPE_COPY0);
    assert_eq!(read_u64_le(&buf, 0xb0), 0x0001_0000_3000);
    assert_eq!(read_u64_le(&buf, 0xb8), 4096);
    assert_eq!(read_u32_le(&buf, 0xc0), ADDR_SYSMEM);
    assert_eq!(read_u32_le(&buf, 0x130), 0x5678);

    // Promote context entry exact layout
    let entry = Nv2080GpuPromoteCtxBufferEntry {
        gpu_phys_addr: 0xDEAD_BEEF_0000,
        gpu_virt_addr: 0xCAFE_BABE_0000,
        size: 0x8000,
        phys_attr: 0x07,
        buffer_id: 3,
        b_initialize: true,
        b_nonmapped: false,
    };
    let promote = Nv2080GpuPromoteCtxRequest {
        engine_type: NV2080_ENGINE_TYPE_GR0,
        h_client: 1,
        ch_id: 2,
        h_chan_client: 1,
        h_object: 4,
        h_virt_memory: 5,
        virt_address: 0x9000_0000,
        size: 0x10000,
        entries: &[entry],
    };
    let pn = promote.encode(&mut buf).unwrap();
    assert_eq!(pn, 0x230);
    assert_eq!(read_u32_le(&buf, 0x28), 1);
    assert_eq!(read_u64_le(&buf, 0x30), 0xDEAD_BEEF_0000);
    assert_eq!(read_u64_le(&buf, 0x38), 0xCAFE_BABE_0000);
    assert_eq!(read_u32_le(&buf, 0x48), 0x07);
    assert_eq!(buf[0x4c], 3);
    assert_eq!(buf[0x4e], 1);
    assert_eq!(buf[0x4f], 0);
}

#[test]
fn test_plan_ordering_parent_child_and_handle_uniqueness() {
    for engine in [
        TargetEngine::Copy(0),
        TargetEngine::Compute,
        TargetEngine::Graphics3D,
    ] {
        let mut plan = ChannelBringupPlan::empty();
        plan.build(&ga10x_facts(), &default_req(engine)).unwrap();

        let ops = plan.ops_slice();
        assert!(ops.len() >= 15);
        assert_eq!(ops[0].class_or_cmd, NV01_ROOT_CLIENT);
        assert_eq!(ops[0].h_parent, NV01_NULL_OBJECT);

        // Verify unique handles for every AllocObject op and parent created before child
        let mut created = [0u32; MAX_PLAN_OPS];
        let mut created_len = 0usize;
        for (i, op) in ops.iter().enumerate() {
            assert_eq!(op.step_index as usize, i);
            if op.kind == BringupOpKind::AllocObject {
                assert_ne!(op.h_object, 0);
                for &existing in &created[..created_len] {
                    assert_ne!(existing, op.h_object, "duplicate handle allocated");
                }
                if op.h_parent != NV01_NULL_OBJECT {
                    assert!(
                        created[..created_len].contains(&op.h_parent),
                        "parent must be allocated before child at step {i}"
                    );
                }
                created[created_len] = op.h_object;
                created_len += 1;
            }
        }

        // Scheduling comes AFTER channel and engine creation
        let engine_pos = ops
            .iter()
            .position(|o| {
                o.h_object == plan.handles.h_engine && o.kind == BringupOpKind::AllocObject
            })
            .unwrap();
        let sched_ch_pos = ops
            .iter()
            .position(|o| o.class_or_cmd == NVA06F_CTRL_CMD_GPFIFO_SCHEDULE)
            .unwrap();
        let sched_tsg_pos = ops
            .iter()
            .position(|o| o.class_or_cmd == NVA06C_CTRL_CMD_GPFIFO_SCHEDULE)
            .unwrap();
        assert!(sched_ch_pos > engine_pos);
        assert!(sched_tsg_pos > sched_ch_pos);
    }
}

#[test]
fn test_teardown_and_partial_failure_rollback_all_steps() {
    let mut plan = ChannelBringupPlan::empty();
    plan.build(&ga10x_facts(), &default_req(TargetEngine::Graphics3D))
        .unwrap();

    let mut full_td = TeardownPlan::empty();
    let count = plan.build_teardown(&mut full_td).unwrap();
    assert!(count > 0);
    // First teardown ops are schedule disables, last free is root client
    assert_eq!(full_td.as_slice()[0].kind, TeardownOpKind::ScheduleDisable);
    assert_eq!(
        full_td.as_slice()[count - 1].h_object,
        plan.handles.h_client
    );

    // Every partial failure index 0..=op_count must succeed and mirror exact reverse order
    let mut rb = TeardownPlan::empty();
    for fail_idx in 0..=plan.op_count {
        let rb_len = plan
            .build_rollback_for_failed_step(fail_idx, &mut rb)
            .unwrap();
        let mut prev_step = usize::MAX;
        for td in rb.as_slice() {
            assert!((td.alloc_step_ref as usize) < fail_idx);
            assert!((td.alloc_step_ref as usize) < prev_step);
            prev_step = td.alloc_step_ref as usize;
        }
        assert_eq!(rb.len, rb_len);
    }

    assert_eq!(
        plan.build_rollback_for_failed_step(plan.op_count + 1, &mut rb),
        Err(ChannelAllocError::StepOutOfRange)
    );
}

#[test]
fn test_existing_client_not_freed_and_determinism() {
    let mut req = default_req(TargetEngine::Copy(1));
    req.existing_client = Some(0xBEEF_0001);

    let mut plan_a = ChannelBringupPlan::empty();
    let mut plan_b = ChannelBringupPlan::empty();
    plan_a.build(&ga10x_facts(), &req).unwrap();
    plan_b.build(&ga10x_facts(), &req).unwrap();

    assert!(!plan_a.handles.owns_client);
    assert_eq!(plan_a.handles.h_client, 0xBEEF_0001);
    assert_eq!(plan_a.op_count, plan_b.op_count);

    let mut td = TeardownPlan::empty();
    plan_a.build_teardown(&mut td).unwrap();
    assert!(!td.as_slice().iter().any(|t| t.h_object == 0xBEEF_0001));

    let mut buf_a = [0u8; 600];
    let mut buf_b = [0u8; 600];
    for i in 0..plan_a.op_count {
        assert_eq!(plan_a.ops_slice()[i], plan_b.ops_slice()[i]);
        let len_a = plan_a.encode_step_params(i, &mut buf_a).unwrap();
        let len_b = plan_b.encode_step_params(i, &mut buf_b).unwrap();
        assert_eq!(len_a, len_b);
        assert_eq!(len_a, usize::from(plan_a.ops_slice()[i].param_bytes_len));
        assert_eq!(&buf_a[..len_a], &buf_b[..len_b]);
    }
}

#[test]
fn test_reply_decoders_and_truncated_or_bad_errors() {
    // Truncated replies -> BufferTooSmall
    assert_eq!(
        decode_gsp_control_reply_header(&[0u8; 19]),
        Err(ChannelAllocError::BufferTooSmall)
    );
    assert_eq!(
        decode_work_submit_token_reply(&[0u8; 3]),
        Err(ChannelAllocError::BufferTooSmall)
    );
    assert_eq!(
        decode_channel_alloc_reply(&[0u8; 375]),
        Err(ChannelAllocError::BufferTooSmall)
    );
    let mut eng_list = SubdeviceEngineList::empty();
    assert_eq!(
        decode_subdevice_engines_v2_reply(&[0u8; 339], &mut eng_list),
        Err(ChannelAllocError::BufferTooSmall)
    );

    // Out-of-bounds engine count -> BadReplyCount
    let mut bad_eng = [0u8; SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS];
    bad_eng[0..4].copy_from_slice(&85u32.to_le_bytes());
    assert_eq!(
        decode_subdevice_engines_v2_reply(&bad_eng, &mut eng_list),
        Err(ChannelAllocError::BadReplyCount)
    );

    // Valid engine list + status + work submit token
    let mut good_eng = [0u8; SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS];
    good_eng[0..4].copy_from_slice(&2u32.to_le_bytes());
    good_eng[4..8].copy_from_slice(&NV2080_ENGINE_TYPE_GR0.to_le_bytes());
    good_eng[8..12].copy_from_slice(&NV2080_ENGINE_TYPE_COPY0.to_le_bytes());
    assert_eq!(
        decode_subdevice_engines_v2_reply(&good_eng, &mut eng_list).unwrap(),
        2
    );
    assert_eq!(
        eng_list.as_slice(),
        &[NV2080_ENGINE_TYPE_GR0, NV2080_ENGINE_TYPE_COPY0]
    );

    let tok_bytes = 0xDEAD_0042u32.to_le_bytes();
    assert_eq!(
        decode_work_submit_token_reply(&tok_bytes).unwrap(),
        0xDEAD_0042
    );

    let mut hdr_bytes = [0u8; 20];
    hdr_bytes[0x0c..0x10].copy_from_slice(&0x1fu32.to_le_bytes());
    let hdr = decode_gsp_control_reply_header(&hdr_bytes).unwrap();
    assert!(!hdr.status.is_ok());
    assert_eq!(hdr.status.kind, RmStatusKind::InvalidArgument);

    // Buffer too small on encoder
    let mut tiny = [0u8; 2];
    assert_eq!(
        Nva06fScheduleParams {
            b_enable: true,
            b_skip_submit: false,
            b_skip_enable: false,
        }
        .encode(&mut tiny),
        Err(ChannelAllocError::BufferTooSmall)
    );
    // Conflicting schedule flags
    let mut sched_buf = [0u8; 3];
    assert_eq!(
        Nva06fScheduleParams {
            b_enable: true,
            b_skip_submit: true,
            b_skip_enable: true,
        }
        .encode(&mut sched_buf),
        Err(ChannelAllocError::ScheduleValidation)
    );
}

#[test]
fn test_integration_with_submit_model_ring_config() {
    let mut plan = ChannelBringupPlan::empty();
    let req = default_req(TargetEngine::Copy(0));
    plan.build(&ga10x_facts(), &req).unwrap();

    // Simulate encoding NV_CHANNEL_ALLOC_PARAMS, GSP-RM writing cid=7 back, and decoding it.
    let ch_step = plan
        .ops_slice()
        .iter()
        .position(|o| o.class_or_cmd == AMPERE_CHANNEL_GPFIFO_A)
        .unwrap();
    let mut wire = [0u8; SIZE_NV_CHANNEL_ALLOC_PARAMS];
    plan.encode_step_params(ch_step, &mut wire).unwrap();
    wire[0x8c..0x90].copy_from_slice(&7u32.to_le_bytes());
    let ch_reply = decode_channel_alloc_reply(&wire).unwrap();
    assert_eq!(ch_reply.cid, 7);

    let mut replies = ChannelReplyState::empty();
    assert_eq!(
        plan.to_ring_config(&replies),
        Err(ChannelAllocError::MissingReplyData)
    );
    replies.record_channel_alloc(&ch_reply).unwrap();
    replies.record_runlist_id(2);
    replies.record_work_submit_token(0x0000_0701);

    let ring_cfg = plan.to_ring_config(&replies).unwrap();
    assert_eq!(ring_cfg.chid, 7);
    assert_eq!(ring_cfg.runlist_id, 2);

    let mut ring = ContextRingModel::empty();
    ring.init(ring_cfg).unwrap();
    let mut submit_plan = SubmitPlan::empty();
    ring.submit_dma(0x0002_0000_0000, 128, 1, &mut submit_plan)
        .unwrap();

    // Verify submit_model produced UserdGpPut and Doorbell writes consistent with plan
    assert!(submit_plan
        .as_slice()
        .iter()
        .any(|w| matches!(w, crate::gpu::submit_model::RingWrite::UserdGpPut { reg_offset, .. } if *reg_offset == USERD_GP_PUT_OFFSET)));
    let expected_doorbell_token = (u32::from(ring_cfg.runlist_id) << 16) | u32::from(ring_cfg.chid);
    assert!(submit_plan
        .as_slice()
        .iter()
        .any(|w| matches!(w, crate::gpu::submit_model::RingWrite::Doorbell { reg_offset, token } if *reg_offset == NV_VF_DOORBELL_BAR0_OFFSET && *token == expected_doorbell_token)));
}
