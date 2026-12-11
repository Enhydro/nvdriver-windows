extern crate std;

use std::vec::Vec;

use super::*;

// ---------------------------------------------------------------------------
// Layout proofs (runtime mirrors of the compile-time asserts; header:line in
// the parent module docs). Evidence `[V]`.
// ---------------------------------------------------------------------------

#[test]
fn wire_layouts_match_open_headers() {
    assert_eq!(size_of::<ChannelDmaAllocParams>(), 40);
    assert_eq!(offset_of!(ChannelDmaAllocParams, channel_instance), 0);
    assert_eq!(offset_of!(ChannelDmaAllocParams, h_object_buffer), 4);
    assert_eq!(offset_of!(ChannelDmaAllocParams, h_object_notify), 8);
    assert_eq!(offset_of!(ChannelDmaAllocParams, offset), 12);
    assert_eq!(offset_of!(ChannelDmaAllocParams, p_control), 16);
    assert_eq!(offset_of!(ChannelDmaAllocParams, flags), 24);
    assert_eq!(offset_of!(ChannelDmaAllocParams, channel_pb_size), 28);
    assert_eq!(offset_of!(ChannelDmaAllocParams, sub_device_id), 32);

    assert_eq!(size_of::<ChannelPioAllocParams>(), 16);
    assert_eq!(offset_of!(ChannelPioAllocParams, channel_instance), 0);
    assert_eq!(offset_of!(ChannelPioAllocParams, h_object_notify), 4);
    assert_eq!(offset_of!(ChannelPioAllocParams, p_control), 8);

    assert_eq!(size_of::<DisplayChannelPushbufferParams>(), 56);
    assert_eq!(offset_of!(DisplayChannelPushbufferParams, address_space), 0);
    assert_eq!(offset_of!(DisplayChannelPushbufferParams, physical_addr), 8);
    assert_eq!(offset_of!(DisplayChannelPushbufferParams, limit), 16);
    assert_eq!(offset_of!(DisplayChannelPushbufferParams, cache_snoop), 24);
    assert_eq!(offset_of!(DisplayChannelPushbufferParams, hclass), 28);
    assert_eq!(
        offset_of!(DisplayChannelPushbufferParams, channel_instance),
        32
    );
    assert_eq!(offset_of!(DisplayChannelPushbufferParams, valid), 36);
    assert_eq!(
        offset_of!(DisplayChannelPushbufferParams, pb_target_aperture),
        40
    );
    assert_eq!(
        offset_of!(DisplayChannelPushbufferParams, channel_pb_size),
        44
    );
    assert_eq!(
        offset_of!(DisplayChannelPushbufferParams, sub_device_id),
        48
    );

    assert_eq!(size_of::<DisplayRootAllocParams>(), 12);
}

#[test]
fn cross_root_params_agree_with_g5_3() {
    // G5-3's planner-side `Nvc670AllocParams` and this module's wire-layout
    // witness `DisplayRootAllocParams` describe the same 12 header bytes;
    // pin them byte-identical so the definitions cannot drift apart.
    use crate::gpu::display::gate5_rm_sequence_model::Nvc670AllocParams;
    let g5_3 = Nvc670AllocParams {
        num_heads: 4,
        num_sors: 3,
        num_dsis: 2,
    };
    let mut bytes = [0u8; Nvc670AllocParams::SIZE];
    g5_3.encode(&mut bytes);
    assert_eq!(
        bytes,
        [4, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0],
        "G5-3 encoding must match DisplayRootAllocParams field order 0/4/8"
    );
    let mine = DisplayRootAllocParams {
        num_heads: 4,
        num_sors: 3,
        num_dsis: 2,
    };
    assert_eq!(
        mine.num_heads,
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    );
    assert_eq!(
        mine.num_sors,
        u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]])
    );
    assert_eq!(
        mine.num_dsis,
        u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]])
    );
}

// ---------------------------------------------------------------------------
// Byte-exact encoder goldens
// ---------------------------------------------------------------------------

fn u32le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

#[test]
fn dma_alloc_params_encode_r570_fresh_vector() {
    // Core instance 0, fresh (offset 0), sub-device BIT(0).
    let p = ChannelDmaAllocParams::r570_fresh(0, 0);
    let mut out = [0xAAu8; 40];
    assert_eq!(p.encode(&mut out), Ok(40));
    assert_eq!(&out[0..4], &u32le(0));
    assert_eq!(&out[4..16], &[0u8; 12]); // buffer/notify handles + offset
    assert_eq!(&out[16..24], &[0u8; 8]); // pControl
    assert_eq!(&out[24..32], &[0u8; 8]); // flags + size code
    assert_eq!(&out[32..36], &u32le(1)); // subDeviceId
    assert_eq!(&out[36..40], &[0u8; 4]); // C tail padding

    // Window instance 2 with a resume PUT offset.
    let p = ChannelDmaAllocParams::r570_fresh(2, 0x1C);
    let mut out = [0u8; 40];
    assert_eq!(p.encode(&mut out), Ok(40));
    assert_eq!(&out[0..4], &u32le(2));
    assert_eq!(&out[12..16], &u32le(0x1C));
    assert_eq!(&out[32..36], &u32le(1));

    // Short buffers fail closed without partial writes.
    let mut short = [0xBBu8; 39];
    assert_eq!(p.encode(&mut short), Err(EncodeError::BufferTooSmall));
    assert!(short.iter().all(|b| *b == 0xBB));
}

#[test]
fn pio_alloc_params_encode_cursor_vector() {
    let p = ChannelPioAllocParams::cursor(1);
    let mut out = [0u8; 16];
    assert_eq!(p.encode(&mut out), Ok(16));
    assert_eq!(&out[0..4], &u32le(1));
    assert_eq!(&out[4..16], &[0u8; 12]);
    let mut short = [0u8; 15];
    assert_eq!(p.encode(&mut short), Err(EncodeError::BufferTooSmall));
}

#[test]
fn pushbuffer_register_encodes_host_coherent_vector() {
    // 4 KiB host-coherent pushbuffer at a 4 KiB-aligned PA for the core
    // channel: aperture must be PHYS_PCI_COHERENT (3), not PHYS_PCI (2).
    let p = DisplayChannelPushbufferParams::r570_register(
        NVC67D_CORE_CHANNEL_DMA,
        0,
        ADDR_SYSMEM,
        1,
        0x1234_5000,
        4096,
    )
    .unwrap();
    let mut out = [0u8; 56];
    assert_eq!(p.encode(&mut out), Ok(56));
    assert_eq!(&out[0..4], &u32le(1)); // ADDR_SYSMEM
    assert_eq!(&out[4..8], &[0u8; 4]); // C padding
    assert_eq!(&out[8..16], &0x1234_5000u64.to_le_bytes());
    assert_eq!(&out[16..24], &0xFFFu64.to_le_bytes());
    assert_eq!(&out[24..28], &u32le(1)); // cacheSnoop
    assert_eq!(&out[28..32], &u32le(0xC67D));
    assert_eq!(&out[32..36], &u32le(0)); // instance
    assert_eq!(out[36], 1); // valid
    assert_eq!(&out[37..40], &[0u8; 3]); // C padding
    assert_eq!(&out[40..44], &u32le(3)); // PHYS_PCI_COHERENT
    assert_eq!(&out[44..48], &u32le(0)); // PB_SIZE_4KB
    assert_eq!(&out[48..52], &u32le(1)); // subDeviceId
    assert_eq!(&out[52..56], &[0u8; 4]); // C tail padding
}

#[test]
fn pushbuffer_register_covers_all_three_memory_targets() {
    // Non-coherent sysmem: PHYS_PCI (2), snoop 0.
    let p = DisplayChannelPushbufferParams::r570_register(
        NVC67E_WINDOW_CHANNEL_DMA,
        3,
        ADDR_SYSMEM,
        0,
        0x2000,
        4096,
    )
    .unwrap();
    assert_eq!(p.pb_target_aperture, PB_TARGET_PHYS_PCI);
    // VRAM: PHYS_NVM (1).
    let p = DisplayChannelPushbufferParams::r570_register(
        NVC67E_WINDOW_CHANNEL_DMA,
        3,
        ADDR_FBMEM,
        0,
        0x1_0000_0000,
        4096,
    )
    .unwrap();
    assert_eq!(p.pb_target_aperture, PB_TARGET_PHYS_NVM);
    // Rejects zero PA and non-4 KiB sizes (only 4 KiB modelled).
    assert_eq!(
        DisplayChannelPushbufferParams::r570_register(0xC67D, 0, ADDR_SYSMEM, 1, 0, 4096)
            .unwrap_err(),
        EncodeError::InvalidPushbuffer
    );
    assert_eq!(
        DisplayChannelPushbufferParams::r570_register(0xC67D, 0, ADDR_SYSMEM, 1, 0x1000, 8192)
            .unwrap_err(),
        EncodeError::InvalidPushbuffer
    );
}

#[test]
fn pushbuffer_cursor_register_sets_valid_zero_only() {
    let p = DisplayChannelPushbufferParams::cursor(NVC67A_CURSOR_IMM_CHANNEL_PIO, 1);
    let mut out = [0u8; 56];
    assert_eq!(p.encode(&mut out), Ok(56));
    assert_eq!(&out[0..28], &[0u8; 28]); // no address/limit/snoop
    assert_eq!(&out[28..32], &u32le(0xC67A));
    assert_eq!(&out[32..36], &u32le(1));
    assert_eq!(out[36], 0); // valid = FALSE
    assert_eq!(&out[40..48], &[0u8; 8]); // no aperture/size
    assert_eq!(&out[48..52], &u32le(1)); // subDeviceId still set (R570)
    let mut short = [0u8; 55];
    assert_eq!(p.encode(&mut short), Err(EncodeError::BufferTooSmall));
}

#[test]
fn aperture_and_size_math_mirror_rm() {
    assert_eq!(
        resolve_pb_aperture(ADDR_SYSMEM, 1),
        PB_TARGET_PHYS_PCI_COHERENT
    );
    assert_eq!(resolve_pb_aperture(ADDR_SYSMEM, 0), PB_TARGET_PHYS_PCI);
    assert_eq!(resolve_pb_aperture(ADDR_FBMEM, 0), PB_TARGET_PHYS_NVM);
    assert_eq!(resolve_pb_aperture(ADDR_FBMEM, 1), PB_TARGET_PHYS_NVM);
    assert_eq!(resolve_pb_aperture(99, 1), PB_TARGET_PHYS_NVM);
    assert_eq!(pb_size_bytes(CHANNEL_PB_SIZE_4KB), Some(4096));
    assert_eq!(pb_size_bytes(CHANNEL_PB_SIZE_64KB), Some(65536));
    assert_eq!(pb_size_bytes(5), None);
    assert!(pb_size_fits_limit(CHANNEL_PB_SIZE_4KB, 0xFFF));
    assert!(!pb_size_fits_limit(CHANNEL_PB_SIZE_8KB, 0xFFF));
    assert!(!pb_size_fits_limit(7, u64::MAX));
}

#[test]
fn taxonomy_handles_and_bar0_map() {
    assert_eq!(EvoChannelKind::Core.class(), 0xC67D);
    assert_eq!(EvoChannelKind::Window.class(), 0xC67E);
    assert_eq!(EvoChannelKind::WindowImm.class(), 0xC67B);
    assert_eq!(EvoChannelKind::CursorPio.class(), 0xC67A);
    assert!(EvoChannelKind::Core.is_dma());
    assert!(!EvoChannelKind::CursorPio.is_dma());
    assert_eq!(
        EvoChannelKind::from_class(0xC67D),
        Some(EvoChannelKind::Core)
    );
    assert_eq!(EvoChannelKind::from_class(0xDEAD), None);
    assert_eq!(channel_handle(0xC67D, 0), 0xC67D_0000);
    assert_eq!(channel_handle(0xC67E, 2), 0xC67E_0002);
    assert_eq!(root_handle(NVC670_DISPLAY), 0xC670_0000);
    assert_eq!(
        user_channel_bar0(0xC67D, 0),
        Some(UserChannelBar0 {
            base: 0x68_0000,
            size: 0x1_0000
        })
    );
    assert_eq!(user_channel_bar0(0xC67D, 1), None); // core has one instance
    assert_eq!(
        user_channel_bar0(0xC67E, 2),
        Some(UserChannelBar0 {
            base: 0x69_2000,
            size: 0x1000
        })
    );
    assert_eq!(
        user_channel_bar0(0xC67B, 0).map(|u| u.base),
        Some(0x6B_0000)
    );
    assert_eq!(
        user_channel_bar0(0xC67A, 1).map(|u| u.base),
        Some(0x6D_9000)
    );
    assert_eq!(user_channel_bar0(0xC670, 0), None);
    assert_eq!(put_reg_offset(0xC67D), Some(0));
    assert_eq!(get_reg_offset(0xC67E), Some(4));
    assert_eq!(put_reg_offset(0xC67A), None);
    assert!(is_initial_control_state(0, 0));
    assert!(!is_initial_control_state(4, 0));
    assert!(is_channel_idle(0x20, 0x20));
    assert!(!is_channel_idle(0x20, 0x1C));
    assert!(put_get_in_range(0));
    assert!(put_get_in_range(0xFFC));
    assert!(!put_get_in_range(0x1000));
    assert!(!put_get_in_range(2));
}

#[test]
fn ctxdma_descriptors_match_nouveau_bindings() {
    let n = NotifierCtxDma::for_slot(0xF000_0000, 0x1_0000_0000, 3).unwrap();
    assert_eq!(n.target, DMA_TARGET_VRAM);
    assert_eq!(n.access, DMA_ACCESS_RDWR);
    assert_eq!(n.start, 0x1_0000_0030);
    assert_eq!(n.limit, 0x1_0000_102F);
    assert_eq!(NotifierCtxDma::for_slot(1, 0x1001, 0), None); // unaligned
    let iso = IsoCtxDma::whole_vram(0xFB00_0004, 0x2_0000_0000).unwrap();
    assert_eq!((iso.start, iso.limit), (0, 0x1_FFFF_FFFF));
    assert_eq!(IsoCtxDma::whole_vram(1, 0), None);
}

// ---------------------------------------------------------------------------
// Plan validation
// ---------------------------------------------------------------------------

const CORE_PB: PushbufferDesc = PushbufferDesc {
    phys_addr: 0x10_0000,
    address_space: ADDR_SYSMEM,
    cache_snoop: 1,
};
const WIN_PB: PushbufferDesc = PushbufferDesc {
    phys_addr: 0x20_0000,
    address_space: ADDR_SYSMEM,
    cache_snoop: 1,
};

fn gate5_channels() -> [PlannedChannel; 2] {
    [
        PlannedChannel {
            kind: EvoChannelKind::Core,
            instance: 0,
            pushbuffer: Some(CORE_PB),
            initial_put: 0,
        },
        PlannedChannel {
            kind: EvoChannelKind::Window,
            instance: 0,
            pushbuffer: Some(WIN_PB),
            initial_put: 0,
        },
    ]
}

fn gate5_plan() -> ChannelPlan {
    ChannelPlan::build(1, 2, 3, 4, 5, 6, &gate5_channels()).unwrap()
}

#[test]
fn plan_validation_rejects_bad_specs() {
    // Zero handles.
    assert_eq!(
        ChannelPlan::build(0, 2, 3, 4, 5, 6, &gate5_channels()).unwrap_err(),
        PlanError::ZeroHandle
    );
    // Duplicate handles.
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 5, &gate5_channels()).unwrap_err(),
        PlanError::DuplicateHandle
    );
    // No channels / too many.
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &[]).unwrap_err(),
        PlanError::NoChannels
    );
    let many = [gate5_channels()[1]; MAX_PLAN_CHANNELS + 1];
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &many).unwrap_err(),
        PlanError::TooManyChannels
    );
    // Core must be first with instance 0.
    let win_first = [gate5_channels()[1], gate5_channels()[0]];
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &win_first).unwrap_err(),
        PlanError::CoreNotFirst
    );
    let mut bad_core = gate5_channels();
    bad_core[0].instance = 1;
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &bad_core).unwrap_err(),
        PlanError::CoreInstanceNonzero
    );
    // Window instance >= 32 rejected.
    let mut bad_win = gate5_channels();
    bad_win[1].instance = 32;
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &bad_win).unwrap_err(),
        PlanError::WindowInstanceTooBig
    );
    // DMA without pushbuffer / PIO with pushbuffer.
    let mut no_pb = gate5_channels();
    no_pb[1].pushbuffer = None;
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &no_pb).unwrap_err(),
        PlanError::DmaNeedsPushbuffer
    );
    let pio_pb = [
        gate5_channels()[0],
        PlannedChannel {
            kind: EvoChannelKind::CursorPio,
            instance: 0,
            pushbuffer: Some(WIN_PB),
            initial_put: 0,
        },
    ];
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &pio_pb).unwrap_err(),
        PlanError::PioTakesNoPushbuffer
    );
    // Misaligned / zero pushbuffer, bad address space.
    for pb in [
        PushbufferDesc {
            phys_addr: 0,
            address_space: ADDR_SYSMEM,
            cache_snoop: 1,
        },
        PushbufferDesc {
            phys_addr: 0x1001,
            address_space: ADDR_SYSMEM,
            cache_snoop: 1,
        },
        PushbufferDesc {
            phys_addr: 0x1000,
            address_space: 7,
            cache_snoop: 1,
        },
    ] {
        let mut bad = gate5_channels();
        bad[1].pushbuffer = Some(pb);
        assert_eq!(
            ChannelPlan::build(1, 2, 3, 4, 5, 6, &bad).unwrap_err(),
            PlanError::MisalignedPushbuffer
        );
    }
    // Duplicate (class, instance) pairs collide on the channel handle.
    let base = gate5_channels();
    let dup = std::vec![base[0], base[1], base[1]];
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &dup).unwrap_err(),
        PlanError::DuplicateHandle
    );
    // Cursor plan validates (core + cursor head 1).
    let cursor = [
        gate5_channels()[0],
        PlannedChannel {
            kind: EvoChannelKind::CursorPio,
            instance: 1,
            pushbuffer: None,
            initial_put: 0,
        },
    ];
    assert_eq!(
        ChannelPlan::build(1, 2, 3, 4, 5, 6, &cursor)
            .unwrap()
            .channel_count,
        2
    );
}

// ---------------------------------------------------------------------------
// SimGpu-style oracle: scripted fake transport with golden traces
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    Alloc(u32, u32, u32, u32, Vec<u8>),
    Control(u32, u32, u32, Vec<u8>),
    Free(u32, u32, u32),
}

/// Deterministic fake GSP-RM: records every call, fails the `fail_at`-th
/// call (0-based) with `0xF00D`, optionally fails all frees.
struct FakeTransport {
    ops: Vec<Op>,
    fail_at: Option<usize>,
    fail_frees: bool,
}

impl FakeTransport {
    fn new() -> Self {
        Self {
            ops: Vec::new(),
            fail_at: None,
            fail_frees: false,
        }
    }

    fn record(&mut self, op: Op) -> Result<(), u32> {
        let idx = self.ops.len();
        // Controls capture params by value (the model passes `&mut`, so
        // clone before the call observes any mutation).
        self.ops.push(op);
        if self.fail_at == Some(idx) {
            Err(0xF00D)
        } else {
            Ok(())
        }
    }
}

impl EvoChannelTransport for FakeTransport {
    type Error = u32;

    fn rm_alloc(
        &mut self,
        client: u32,
        parent: u32,
        handle: u32,
        class: u32,
        params: &[u8],
    ) -> Result<(), u32> {
        self.record(Op::Alloc(client, parent, handle, class, params.to_vec()))
    }

    fn rm_control(
        &mut self,
        client: u32,
        object: u32,
        cmd: u32,
        params: &mut [u8],
    ) -> Result<(), u32> {
        self.record(Op::Control(client, object, cmd, params.to_vec()))
    }

    fn rm_free(&mut self, client: u32, parent: u32, handle: u32) -> Result<(), u32> {
        let op = Op::Free(client, parent, handle);
        let idx = self.ops.len();
        self.ops.push(op);
        if self.fail_frees || self.fail_at == Some(idx) {
            Err(0xF00E)
        } else {
            Ok(())
        }
    }
}

fn pb_bytes(class: u32, inst: u32, pa: u64) -> Vec<u8> {
    let p = DisplayChannelPushbufferParams::r570_register(class, inst, ADDR_SYSMEM, 1, pa, 4096)
        .unwrap();
    let mut out = std::vec![0u8; 56];
    p.encode(&mut out).unwrap();
    out
}

fn dma_bytes(inst: u32) -> Vec<u8> {
    let p = ChannelDmaAllocParams::r570_fresh(inst, 0);
    let mut out = std::vec![0u8; 40];
    p.encode(&mut out).unwrap();
    out
}

#[test]
fn oracle_golden_bring_up_trace() {
    let plan = gate5_plan();
    let mut t = FakeTransport::new();
    let mut seq = EvoChannelSequencer::new(&mut t);
    assert_eq!(seq.bring_up(&plan), Ok(4)); // common + root + core + window
                                            // Golden order: common, root, then per channel register + alloc.
    assert_eq!(
        t.ops,
        std::vec![
            Op::Alloc(1, 2, 5, 0x73, Vec::new()),
            Op::Alloc(1, 2, 6, 0xC670, Vec::new()),
            Op::Control(3, 4, 0x2080_0A58, pb_bytes(0xC67D, 0, 0x10_0000)),
            Op::Alloc(1, 6, 0xC67D_0000, 0xC67D, dma_bytes(0)),
            Op::Control(3, 4, 0x2080_0A58, pb_bytes(0xC67E, 0, 0x20_0000)),
            Op::Alloc(1, 6, 0xC67E_0000, 0xC67E, dma_bytes(0)),
        ]
    );
}

#[test]
fn oracle_rollback_frees_exact_prefix_in_reverse() {
    let plan = gate5_plan();
    // (fail_at_op, expected_step, expected_free_tail). Frees run in
    // reverse: channels, then root, then common. No unregister control.
    let cases: [(usize, BringUpStep, Vec<Op>); 6] = [
        (
            0,
            BringUpStep::AllocCommon,
            Vec::new(), // nothing allocated yet
        ),
        (1, BringUpStep::AllocRoot, std::vec![Op::Free(1, 2, 5)]),
        (
            2,
            BringUpStep::RegisterPushbuffer {
                class: 0xC67D,
                instance: 0,
            },
            std::vec![Op::Free(1, 2, 6), Op::Free(1, 2, 5)],
        ),
        (
            3,
            BringUpStep::AllocChannel {
                class: 0xC67D,
                instance: 0,
            },
            std::vec![Op::Free(1, 2, 6), Op::Free(1, 2, 5)],
        ),
        (
            4,
            BringUpStep::RegisterPushbuffer {
                class: 0xC67E,
                instance: 0,
            },
            std::vec![
                Op::Free(1, 6, 0xC67D_0000),
                Op::Free(1, 2, 6),
                Op::Free(1, 2, 5),
            ],
        ),
        (
            5,
            BringUpStep::AllocChannel {
                class: 0xC67E,
                instance: 0,
            },
            std::vec![
                Op::Free(1, 6, 0xC67D_0000),
                Op::Free(1, 2, 6),
                Op::Free(1, 2, 5),
            ],
        ),
    ];
    for (fail_at, step, free_tail) in cases {
        let mut t = FakeTransport::new();
        t.fail_at = Some(fail_at);
        let mut seq = EvoChannelSequencer::new(&mut t);
        let err = seq.bring_up(&plan).unwrap_err();
        assert_eq!(err.step, step, "fail_at={fail_at}");
        assert_eq!(err.error, SeqFault::Transport(0xF00D));
        assert_eq!(err.rolled_back as usize, free_tail.len());
        assert!(!err.rollback_failed);
        // The trace is the failing prefix plus exactly the free tail, and
        // no second pushbuffer control (no unregister) appears.
        assert_eq!(t.ops.len(), fail_at + 1 + free_tail.len());
        assert_eq!(&t.ops[fail_at + 1..], &free_tail[..]);
        // Rollback adds no controls: the only pushbuffer controls are the
        // register steps at op indices 2 (core) and 4 (window).
        let controls = t
            .ops
            .iter()
            .filter(|op| matches!(op, Op::Control(..)))
            .count();
        assert_eq!(
            controls,
            (usize::from(fail_at >= 2) + usize::from(fail_at >= 4))
        );
    }
}

#[test]
fn oracle_rollback_reports_free_failures() {
    let plan = gate5_plan();
    let mut t = FakeTransport::new();
    t.fail_at = Some(5); // window alloc fails
    t.fail_frees = true; // ... and every rollback free fails too
    let mut seq = EvoChannelSequencer::new(&mut t);
    let err = seq.bring_up(&plan).unwrap_err();
    assert_eq!(
        err.step,
        BringUpStep::AllocChannel {
            class: 0xC67E,
            instance: 0
        }
    );
    assert_eq!(err.rolled_back, 0);
    assert!(err.rollback_failed);
}

#[test]
fn oracle_teardown_reverses_bring_up_with_no_unregister() {
    let plan = gate5_plan();
    let mut t = FakeTransport::new();
    let mut seq = EvoChannelSequencer::new(&mut t);
    assert_eq!(seq.bring_up(&plan), Ok(4));
    seq.transport_mut().ops.clear();
    assert_eq!(seq.tear_down(&plan), 0);
    // Channels reverse (window, core), then root, then common. Zero
    // controls: teardown never unregisters pushbuffers.
    assert_eq!(
        seq.transport_mut().ops,
        std::vec![
            Op::Free(1, 6, 0xC67E_0000),
            Op::Free(1, 6, 0xC67D_0000),
            Op::Free(1, 2, 6),
            Op::Free(1, 2, 5),
        ]
    );
}

#[test]
fn oracle_cursor_channel_trace() {
    let channels = [
        gate5_channels()[0],
        PlannedChannel {
            kind: EvoChannelKind::CursorPio,
            instance: 1,
            pushbuffer: None,
            initial_put: 0,
        },
    ];
    let plan = ChannelPlan::build(1, 2, 3, 4, 5, 6, &channels).unwrap();
    let mut t = FakeTransport::new();
    let mut seq = EvoChannelSequencer::new(&mut t);
    assert_eq!(seq.bring_up(&plan), Ok(4));
    // Cursor: valid=0 registration then 16-byte PIO alloc params.
    let pio = ChannelPioAllocParams::cursor(1);
    let mut pio_bytes = std::vec![0u8; 16];
    pio.encode(&mut pio_bytes).unwrap();
    let cur = DisplayChannelPushbufferParams::cursor(0xC67A, 1);
    let mut cur_bytes = std::vec![0u8; 56];
    cur.encode(&mut cur_bytes).unwrap();
    assert_eq!(
        &seq.transport_mut().ops[4..],
        &[
            Op::Control(3, 4, 0x2080_0A58, cur_bytes),
            Op::Alloc(1, 6, 0xC67A_0001, 0xC67A, pio_bytes),
        ]
    );
    seq.transport_mut().ops.clear();
    assert_eq!(seq.tear_down(&plan), 0);
    assert_eq!(
        seq.transport_mut().ops,
        std::vec![
            Op::Free(1, 6, 0xC67A_0001),
            Op::Free(1, 6, 0xC67D_0000),
            Op::Free(1, 2, 6),
            Op::Free(1, 2, 5),
        ]
    );
}

// ---------------------------------------------------------------------------
// Deterministic property tests (xorshift seeds; no external crates)
// ---------------------------------------------------------------------------

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

/// Builds a random channel list: always core-first, 1..=4 channels, window
/// instances in range, 4 KiB-aligned pushbuffer PAs, occasional cursor.
fn random_channels(rng: &mut XorShift) -> Vec<PlannedChannel> {
    let mut out = Vec::new();
    out.push(PlannedChannel {
        kind: EvoChannelKind::Core,
        instance: 0,
        pushbuffer: Some(PushbufferDesc {
            phys_addr: (rng.below(0x1000) + 1) * 0x1000,
            address_space: if rng.below(2) == 0 {
                ADDR_SYSMEM
            } else {
                ADDR_FBMEM
            },
            cache_snoop: u32::from(rng.below(2) == 0),
        }),
        initial_put: 0,
    });
    for _ in 0..rng.below(4) {
        let cursor = rng.below(4) == 0;
        let kind = if cursor {
            EvoChannelKind::CursorPio
        } else {
            EvoChannelKind::Window
        };
        // Draw an instance whose channel handle is still unused.
        let mut instance = u32::from(rng.below(8) as u8);
        for _ in 0..9 {
            let h = channel_handle(kind.class(), instance);
            if !out
                .iter()
                .any(|c: &PlannedChannel| channel_handle(c.kind.class(), c.instance) == h)
            {
                break;
            }
            instance = (instance + 1) % 8;
        }
        out.push(PlannedChannel {
            kind,
            instance,
            pushbuffer: if cursor {
                None
            } else {
                Some(PushbufferDesc {
                    phys_addr: (rng.below(0x1000) + 1) * 0x1000,
                    address_space: ADDR_SYSMEM,
                    cache_snoop: 1,
                })
            },
            initial_put: 0,
        });
    }
    out
}

/// Replays an op log and returns the live (allocated, never freed) handle
/// set. The op at `failed_op` (if any) is treated as failed and excluded.
fn live_handles(ops: &[Op], failed_op: Option<usize>) -> Vec<u32> {
    let mut live = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if Some(i) == failed_op {
            continue;
        }
        match op {
            Op::Alloc(_, _, h, _, _) => live.push(*h),
            Op::Free(_, _, h) => {
                let pos = live
                    .iter()
                    .position(|x| x == h)
                    .expect("free of live handle");
                live.remove(pos);
            }
            Op::Control(..) => {}
        }
    }
    live
}

#[test]
fn property_no_panic_balanced_and_deterministic() {
    for seed in [1u64, 7, 0x1234_5678, 0xDEAD_BEEF] {
        let mut rng = XorShift::new(seed);
        for _ in 0..64 {
            let channels = random_channels(&mut rng);
            // Distinct fixed handles far from channel-handle space.
            let plan =
                ChannelPlan::build(0x100, 0x101, 0x102, 0x103, 0x104, 0x105, &channels).unwrap();
            // Clean run: success, then teardown leaves zero live objects.
            let mut t = FakeTransport::new();
            let mut seq = EvoChannelSequencer::new(&mut t);
            assert_eq!(seq.bring_up(&plan), Ok(2 + channels.len() as u32));
            let bring_up_trace = seq.transport_mut().ops.clone();
            assert_eq!(seq.tear_down(&plan), 0);
            assert!(live_handles(&seq.transport_mut().ops, None).is_empty());
            // Deterministic replay: same plan twice, byte-identical trace.
            let mut t2 = FakeTransport::new();
            let mut seq2 = EvoChannelSequencer::new(&mut t2);
            assert_eq!(seq2.bring_up(&plan), Ok(2 + channels.len() as u32));
            assert_eq!(t2.ops, bring_up_trace);
            // Fault at every op: rollback leaves zero live objects and
            // frees exactly the completed prefix in reverse.
            let op_count = bring_up_trace.len();
            for fail_at in 0..op_count {
                let mut tf = FakeTransport::new();
                tf.fail_at = Some(fail_at);
                let mut seqf = EvoChannelSequencer::new(&mut tf);
                let err = seqf.bring_up(&plan).unwrap_err();
                assert_eq!(err.error, SeqFault::Transport(0xF00D));
                assert!(!err.rollback_failed);
                assert!(live_handles(&tf.ops, Some(fail_at)).is_empty());
                // Frees, if any, are a strict suffix in reverse-alloc order.
                let allocs: Vec<u32> = bring_up_trace
                    .iter()
                    .take(fail_at)
                    .filter_map(|op| match op {
                        Op::Alloc(_, _, h, _, _) => Some(*h),
                        _ => None,
                    })
                    .collect();
                let frees: Vec<u32> = tf.ops[fail_at + 1..]
                    .iter()
                    .map(|op| match op {
                        Op::Free(_, _, h) => *h,
                        _ => panic!("rollback emits frees only"),
                    })
                    .collect();
                let mut expect = allocs;
                expect.reverse();
                assert_eq!(frees, expect);
                assert_eq!(err.rolled_back as usize, expect.len());
            }
        }
    }
}

#[test]
fn property_random_specs_either_reject_or_run_clean() {
    let mut rng = XorShift::new(0xE0C);
    for _ in 0..256 {
        let mut channels = random_channels(&mut rng);
        // Corrupt one random aspect (may by chance stay valid).
        match rng.below(6) {
            0 => channels.clear(),
            1 => channels[0].kind = EvoChannelKind::Window,
            2 => channels[0].instance = 1,
            3 => {
                if let Some(last) = channels.last_mut() {
                    last.pushbuffer = None;
                }
            }
            4 => {
                if let Some(last) = channels.last_mut() {
                    last.instance = 32 + u32::from(rng.below(8) as u8);
                }
            }
            _ => {
                if let Some(last) = channels.last_mut() {
                    last.pushbuffer = Some(PushbufferDesc {
                        phys_addr: rng.next(),
                        address_space: ADDR_SYSMEM,
                        cache_snoop: 1,
                    });
                }
            }
        }
        let build = ChannelPlan::build(0x100, 0x101, 0x102, 0x103, 0x104, 0x105, &channels);
        match build {
            Err(_) => {} // rejected before any transport call exists
            Ok(plan) => {
                // A valid draw must run cleanly (no panic path).
                let mut t = FakeTransport::new();
                let mut seq = EvoChannelSequencer::new(&mut t);
                assert!(seq.bring_up(&plan).is_ok());
                assert_eq!(seq.tear_down(&plan), 0);
                assert!(live_handles(&t.ops, None).is_empty());
            }
        }
    }
}
