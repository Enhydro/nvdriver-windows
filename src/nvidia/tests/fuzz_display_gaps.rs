//! Gap-closer property tests for pure display-model pub fns listed in
//! `tools/display_test_coverage_baseline.json` (ticket C-20).
//! Evidence `[V]` offline only: deterministic, no hardware, no
//! external crates. Expected values are restated from the cited
//! open-header/WDK contracts in each module (EDID established
//! timings, DCB device-type nibble, DPCD codes, DP_CTRL bit fields
//! in `ctrl0073dp.h`, rollback budget table) — never from
//! `*_vectors.rs` files, which are untouched.

use nv_win_abi::rm_display_ctrl::{
    NV0073_CTRL_DP_CMD_SET_LANE_COUNT as DP_CMD_SET_LANE_COUNT,
    NV0073_CTRL_DP_CMD_SET_LINK_BW as DP_CMD_SET_LINK_BW,
};
use nv_win_abi::NvStatus;
use nv_win_core::gpu::display::child_model::{child_uid, TARGET_ID_BASE};
use nv_win_core::gpu::display::dcb::DcbDeviceType;
use nv_win_core::gpu::display::dp_aux_train::{
    audit_aux_only, push_branch, push_cr_round, push_eq_round, push_link_config, push_pattern,
    push_sink_setup, push_verify, AuxTrainPlan, AuxTrainStep, MAX_AUX_TRAIN_STEPS,
};
use nv_win_core::gpu::display::dp_link_model::{LinkRate, StatusSample, AUX_RD_INTERVAL_US};
use nv_win_core::gpu::display::dp_stream_params::DpStreamParams;
use nv_win_core::gpu::display::dp_train_sequence::TrainError;
use nv_win_core::gpu::display::dwm_session_model::{
    EnablePath, Fix, SessionInputs, WaitKind, NOTIF_CRTC_VSYNC, NOTIF_MONITORED_FENCE,
};
use nv_win_core::gpu::display::edid::established_mode;
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    dp_ctrl_train_words, dp_ctrl_words_full, DfpAssignSorParams, DpConfigStreamParams, PlanError,
    TrainType, DP_CMD_ENABLE_FEC, DP_CMD_FALLBACK_CONFIG, DP_CMD_FAST_LINK_TRAINING,
    DP_CMD_NO_LINK_TRAINING, DP_CMD_SET_ENHANCED_FRAMING, DP_DATA_ENHANCED_FRAMING, MAX_SORS,
};
use nv_win_core::gpu::display::gate5_rollback_model::{
    cpu_only_plan, ForwardStep, Resource, UndoPlan, UndoStep,
};
use nv_win_core::gpu::display::head_readback::{EvoHeadEvidence, ReadbackError};
use nv_win_core::gpu::display::mpo_model::{MpoCaps, PixelFormat, Rotation};
use nv_win_core::gpu::display::mst_topology_model::{Rad, MAX_RAD_NIBBLES};

#[test]
fn child_uid_is_base_plus_index_exhaustive() {
    // TARGET_ID_BASE (0x100) is the first child target id; each child
    // index maps to a distinct consecutive uid.
    assert_eq!(TARGET_ID_BASE, 0x100);
    let mut prev = None;
    for i in 0u32..=255 {
        let uid = child_uid(i as u8);
        assert_eq!(uid, TARGET_ID_BASE + i, "index {i}");
        if let Some(p) = prev {
            assert!(uid > p, "uids must strictly increase");
        }
        prev = Some(uid);
    }
    assert_eq!(child_uid(0), 0x100);
    assert_eq!(child_uid(255), 0x1ff);
}

#[test]
fn dcb_device_type_from_u8_exhaustive_nibble_oracle() {
    // DCB device type lives in the low nibble (VBIOS DCB 4.x device
    // byte); values 4 and 7..=13 are unassigned. High nibble ignored.
    let oracle = |v: u8| -> Option<DcbDeviceType> {
        match v & 0xf {
            0 => Some(DcbDeviceType::Crt),
            1 => Some(DcbDeviceType::Tv),
            2 => Some(DcbDeviceType::Tmds),
            3 => Some(DcbDeviceType::Lvds),
            5 => Some(DcbDeviceType::Sdi),
            6 => Some(DcbDeviceType::Dp),
            0xe => Some(DcbDeviceType::Eol),
            0xf => Some(DcbDeviceType::Skip),
            _ => None,
        }
    };
    for v in 0u32..=255 {
        let v = v as u8;
        assert_eq!(DcbDeviceType::from_u8(v), oracle(v), "v={v:#x}");
        if let Some(t) = DcbDeviceType::from_u8(v) {
            assert_eq!(t as u8, v & 0xf);
        }
    }
    // Discriminant spot checks from the enum's repr(u8) layout.
    assert_eq!(DcbDeviceType::Dp as u8, 6);
    assert_eq!(DcbDeviceType::Eol as u8, 0xe);
    assert_eq!(DcbDeviceType::Skip as u8, 0xf);
}

#[test]
fn dp_aux_train_push_builders_compose_documented_sequence() {
    // Composition order is the documented phase order (module docs):
    // caps -> power -> link config -> TPS1 -> CR rounds -> TPS2 ->
    // EQ rounds -> verify -> branch.
    let mut plan = AuxTrainPlan::empty();
    push_sink_setup(&mut plan).unwrap();
    push_link_config(&mut plan, LinkRate::Hbr2, 4).unwrap();
    push_pattern(&mut plan, 1).unwrap();
    push_cr_round(&mut plan, 2).unwrap();
    push_pattern(&mut plan, 2).unwrap();
    push_eq_round(&mut plan, 2, 3).unwrap();
    push_verify(&mut plan, LinkRate::Hbr2, 4).unwrap();
    push_branch(&mut plan, Some((LinkRate::Hbr, 2))).unwrap();
    push_branch(&mut plan, None).unwrap();

    let expected = [
        AuxTrainStep::ReadCaps,
        AuxTrainStep::WritePowerD0,
        AuxTrainStep::WriteLinkBw {
            rate: LinkRate::Hbr2,
        },
        AuxTrainStep::WriteLaneCount { lanes: 4 },
        AuxTrainStep::WritePattern { tps: 1 },
        AuxTrainStep::WriteLaneSetAll { vs: 2, pe: 0 },
        AuxTrainStep::ReadStatus {
            timeout_us: AUX_RD_INTERVAL_US,
        },
        AuxTrainStep::ReadAdjust {
            timeout_us: AUX_RD_INTERVAL_US,
        },
        AuxTrainStep::WritePattern { tps: 2 },
        AuxTrainStep::WriteLaneSetAll { vs: 2, pe: 3 },
        AuxTrainStep::ReadStatus {
            timeout_us: AUX_RD_INTERVAL_US,
        },
        AuxTrainStep::ReadAdjust {
            timeout_us: AUX_RD_INTERVAL_US,
        },
        AuxTrainStep::ExpectTrained {
            rate: LinkRate::Hbr2,
            lanes: 4,
        },
        AuxTrainStep::Fallback {
            rate: LinkRate::Hbr,
            lanes: 2,
        },
        AuxTrainStep::Abort,
    ];
    assert_eq!(plan.len, expected.len());
    for (i, step) in expected.iter().enumerate() {
        assert_eq!(plan.steps[i], Some(*step), "step {i}");
    }
    assert!(audit_aux_only(&plan));
    // The documented AUX read interval is the public 4000 us constant.
    assert_eq!(AUX_RD_INTERVAL_US, 4000);
}

#[test]
fn dp_aux_train_push_builders_bounded_by_max_steps() {
    let mut plan = AuxTrainPlan::empty();
    for _ in 0..MAX_AUX_TRAIN_STEPS {
        plan.push(AuxTrainStep::Abort).unwrap();
    }
    assert_eq!(plan.len, MAX_AUX_TRAIN_STEPS);
    assert_eq!(push_sink_setup(&mut plan), Err(TrainError::TooLong));
    assert_eq!(
        push_verify(&mut plan, LinkRate::Rbr, 1),
        Err(TrainError::TooLong)
    );
    assert_eq!(push_branch(&mut plan, None), Err(TrainError::TooLong));
    assert_eq!(plan.len, MAX_AUX_TRAIN_STEPS);
    assert!(audit_aux_only(&plan));
}

#[test]
fn dp_link_model_cr_progress_and_next_lower() {
    // cr_progress(vs): no CR/EQ/lock/align bits, every lane at swing
    // `vs` with no pre-emphasis and no max flags (CR in progress).
    for vs in [0u8, 1, 2, 3, 7, 255] {
        let s = StatusSample::cr_progress(vs);
        assert_eq!(s.status.cr_done_mask, 0);
        assert_eq!(s.status.eq_done_mask, 0);
        assert_eq!(s.status.symbol_lock_mask, 0);
        assert!(!s.status.interlane_align);
        assert!(!s.status.link_status_updated);
        for lane in s.adjust.iter() {
            assert_eq!(lane.vs, vs);
            assert_eq!(lane.pe, 0);
            assert!(!lane.max_vs && !lane.max_pe);
        }
    }
    assert_ne!(StatusSample::cr_progress(3), StatusSample::all_done());

    // next_lower walks the DPCD rate ladder down to None at RBR.
    assert_eq!(LinkRate::Rbr.next_lower(), None);
    assert_eq!(LinkRate::Hbr.next_lower(), Some(LinkRate::Rbr));
    assert_eq!(LinkRate::Hbr2.next_lower(), Some(LinkRate::Hbr));
    assert_eq!(LinkRate::Hbr3.next_lower(), Some(LinkRate::Hbr2));
    let mut r = LinkRate::Hbr3;
    let mut steps = 0;
    while let Some(lower) = r.next_lower() {
        assert!(matches!(
            lower,
            LinkRate::Rbr | LinkRate::Hbr | LinkRate::Hbr2
        ));
        r = lower;
        steps += 1;
        assert!(steps <= 3);
    }
    assert_eq!(r, LinkRate::Rbr);
    assert_eq!(steps, 3);
}

#[test]
fn dwm_session_fix_for_wait_and_apply() {
    // for_wait: each stalled wait kind maps to exactly its documented
    // fix; DMA completion (TDR path) has none.
    assert_eq!(
        Fix::for_wait(WaitKind::FlipVblank),
        Some(Fix::VsyncDelivery)
    );
    assert_eq!(
        Fix::for_wait(WaitKind::SourceVisibility),
        Some(Fix::ScanoutProgrammed)
    );
    assert_eq!(
        Fix::for_wait(WaitKind::FenceProgress),
        Some(Fix::FenceQuery)
    );
    assert_eq!(
        Fix::for_wait(WaitKind::HwQueueMonitoredFence),
        Some(Fix::MonitoredFence)
    );
    assert_eq!(Fix::for_wait(WaitKind::DmaCompletion), None);

    // apply: each fix sets exactly its documented fields (and is
    // idempotent), starting from a broken baseline built off healthy().
    let broken = SessionInputs {
        notif_mask: 0,
        enable_path: EnablePath::ControlInterrupt3,
        vsync_target_matches: false,
        vsync_phys_addr_valid: false,
        query_current_fence_advances: false,
        source_ever_visible: false,
        scanout_programmed: false,
        ..SessionInputs::healthy()
    };

    let mut inp = broken;
    Fix::VsyncDelivery.apply(&mut inp);
    assert_eq!(inp.enable_path, EnablePath::ControlInterrupt2);
    assert_ne!(inp.notif_mask & NOTIF_CRTC_VSYNC, 0);
    assert!(inp.vsync_target_matches && inp.vsync_phys_addr_valid);
    assert!(!inp.query_current_fence_advances && !inp.scanout_programmed);
    let once = inp;
    Fix::VsyncDelivery.apply(&mut inp);
    assert_eq!(inp, once, "apply must be idempotent");

    let mut inp = broken;
    Fix::ScanoutProgrammed.apply(&mut inp);
    assert!(inp.scanout_programmed && inp.source_ever_visible);
    assert_eq!(inp.notif_mask, 0);
    assert!(!inp.vsync_target_matches && !inp.query_current_fence_advances);

    let mut inp = broken;
    Fix::FenceQuery.apply(&mut inp);
    assert!(inp.query_current_fence_advances);
    assert!(!inp.scanout_programmed && !inp.vsync_target_matches);
    assert_eq!(inp.enable_path, EnablePath::ControlInterrupt3);

    let mut inp = broken;
    Fix::MonitoredFence.apply(&mut inp);
    assert_ne!(inp.notif_mask & NOTIF_MONITORED_FENCE, 0);
    assert_eq!(inp.notif_mask & NOTIF_CRTC_VSYNC, 0);
    assert!(!inp.query_current_fence_advances);

    // Fix::code bits are the documented 0..3 ladder positions.
    assert_eq!(Fix::VsyncDelivery.code(), 0);
    assert_eq!(Fix::ScanoutProgrammed.code(), 1);
    assert_eq!(Fix::FenceQuery.code(), 2);
    assert_eq!(Fix::MonitoredFence.code(), 3);
}

#[test]
fn edid_established_mode_table_exhaustive() {
    // VESA EDID established-timings table (bits 0..16 of the
    // established-timings bitmap): (width, height, refresh Hz).
    let table: [(u32, u32, u32); 17] = [
        (720, 400, 70),
        (720, 400, 88),
        (640, 480, 60),
        (640, 480, 67),
        (640, 480, 72),
        (640, 480, 75),
        (800, 600, 56),
        (800, 600, 60),
        (800, 600, 72),
        (800, 600, 75),
        (832, 624, 75),
        (1024, 768, 87),
        (1024, 768, 60),
        (1024, 768, 70),
        (1024, 768, 75),
        (1280, 1024, 75),
        (1152, 870, 75),
    ];
    for (bit, want) in table.iter().enumerate() {
        assert_eq!(established_mode(bit as u8), Some(*want), "bit {bit}");
    }
    for bit in 17u32..=255 {
        assert_eq!(established_mode(bit as u8), None, "bit {bit}");
    }
}

#[test]
fn gate5_rm_tagged_assignments_oracle() {
    // sorAssignListWithTag at offset 40, 8 B (displayMask, sorType)
    // entries per SOR (`ctrl0073dp.h:529-539`), MAX_SORS=4.
    assert_eq!(MAX_SORS, 4);
    let mut buf = [0u8; 80];
    let put = |buf: &mut [u8], off: usize, v: u32| {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    };
    for i in 0..MAX_SORS {
        put(&mut buf, 40 + i * 8, 0x100 + i as u32);
        put(&mut buf, 40 + i * 8 + 4, 0x200 + i as u32);
        // Untouched list at offset 24 must not leak into tagged reads.
        put(&mut buf, 24 + i * 4, 0xdead_0000 + i as u32);
    }
    let got = DfpAssignSorParams::tagged_assignments(&buf);
    for (i, entry) in got.iter().enumerate() {
        assert_eq!(*entry, (0x100 + i as u32, 0x200 + i as u32), "sor {i}");
    }
    // Short/empty buffers decode to zeroes, never panic.
    assert_eq!(
        DfpAssignSorParams::tagged_assignments(&[]),
        [(0, 0); MAX_SORS]
    );
    assert_eq!(
        DfpAssignSorParams::tagged_assignments(&[0xff; 40]),
        [(0, 0); MAX_SORS]
    );
}

#[test]
fn gate5_rm_apply_stream_params_copies_timing_fields() {
    let mut p = DpConfigStreamParams::sst_default(1, 2, true);
    assert_eq!((p.watermark, p.hblank_sym, p.vblank_sym), (0, 0, 0));
    p.apply_stream_params(&DpStreamParams {
        watermark: 111,
        h_blank_sym: 222,
        v_blank_sym: 333,
        tu_size: 44,
    });
    assert_eq!(p.watermark, 111);
    assert_eq!(p.hblank_sym, 222);
    assert_eq!(p.vblank_sym, 333);
    assert_eq!(p.tu_size, 44);
    // Untouched identity fields survive.
    assert_eq!((p.head, p.sor_index, p.dp_link_b), (1, 2, true));
    // Encoded offsets (encode() contract): hblank 24, vblank 28,
    // tu_size 72, watermark 76 (LE u32).
    let mut out = [0u8; DpConfigStreamParams::SIZE];
    p.encode(&mut out);
    let rd = |o: usize| u32::from_le_bytes(out[o..o + 4].try_into().unwrap());
    assert_eq!(rd(24), 222);
    assert_eq!(rd(28), 333);
    assert_eq!(rd(72), 44);
    assert_eq!(rd(76), 111);
}

#[test]
fn gate5_rm_dp_ctrl_words_oracle() {
    // Base SST words (ctrl0073dp.h DP_CTRL fields): cmd =
    // SET_LANE_COUNT | SET_LINK_BW | SET_ENHANCED_FRAMING; data =
    // link_bw<<8 | lane_count | enhanced-framing data bit.
    let base_cmd = DP_CMD_SET_LANE_COUNT | DP_CMD_SET_LINK_BW | DP_CMD_SET_ENHANCED_FRAMING;
    for lanes in [1u32, 2, 4, 8] {
        let (cmd, data) = dp_ctrl_train_words(lanes, 0x14).unwrap();
        assert_eq!(cmd, base_cmd, "lanes={lanes}");
        assert_eq!(data, (0x14 << 8) | lanes | DP_DATA_ENHANCED_FRAMING);
    }
    for bad_lanes in [0u32, 3, 5, 6, 7, 9, 255, u32::MAX] {
        assert_eq!(
            dp_ctrl_train_words(bad_lanes, 0x14),
            Err(PlanError::BadDpCtrlWord),
            "lanes={bad_lanes}"
        );
    }
    assert_eq!(
        dp_ctrl_train_words(4, 0),
        Err(PlanError::BadDpCtrlWord),
        "zero link_bw must fail closed"
    );

    // Full words: train-type/FEC/fallback bits stack on the base.
    let (cmd, data) = dp_ctrl_words_full(2, 0x0a, TrainType::Normal, false, false).unwrap();
    assert_eq!((cmd, data), dp_ctrl_train_words(2, 0x0a).unwrap());
    let (cmd, _) = dp_ctrl_words_full(2, 0x0a, TrainType::Fast, false, false).unwrap();
    assert_eq!(cmd, base_cmd | DP_CMD_FAST_LINK_TRAINING);
    let (cmd, _) = dp_ctrl_words_full(2, 0x0a, TrainType::NoTraining, false, false).unwrap();
    assert_eq!(cmd, base_cmd | DP_CMD_NO_LINK_TRAINING);
    let (cmd, _) = dp_ctrl_words_full(4, 0x1e, TrainType::Fast, true, true).unwrap();
    assert_eq!(
        cmd,
        base_cmd | DP_CMD_FAST_LINK_TRAINING | DP_CMD_ENABLE_FEC | DP_CMD_FALLBACK_CONFIG
    );
    assert!(dp_ctrl_words_full(4, 0x1e, TrainType::Normal, true, false).is_ok());
    assert_eq!(
        dp_ctrl_words_full(3, 0x1e, TrainType::Normal, false, false),
        Err(PlanError::BadDpCtrlWord)
    );
}

#[test]
fn gate5_rollback_budget_table_and_2285_total() {
    // Documented per-step bounds (docs/GATE5_ROLLBACK.md budget table);
    // the full 16-step plan sums to 2285 ms inside the 5000 ms budget.
    let table: [(UndoStep, u64); 16] = [
        (UndoStep::DisarmVblankChain, 0),
        (UndoStep::MaskInterrupts, 10),
        (UndoStep::BlankHead, 25),
        (UndoStep::ProveQuiesce, 250),
        (UndoStep::TeardownEvoChannels, 750),
        (UndoStep::ReleasePushBuffers, 400),
        (UndoStep::FreeSurfacePin, 100),
        (UndoStep::FreeNotifierDma, 100),
        (UndoStep::FreeIsoCtxdma, 100),
        (UndoStep::FreeRootCaps, 300),
        (UndoStep::SorDpPowerDown, 100),
        (UndoStep::ClearDpConfigStream, 50),
        (UndoStep::ClearLinkConfig, 50),
        (UndoStep::AuxPowerD3, 50),
        (UndoStep::ReturnGateDeny, 0),
        (UndoStep::SealJournal, 0),
    ];
    let mut sum = 0u64;
    for (step, want) in table {
        assert_eq!(step.budget_ms(), want, "{step:?}");
        sum += step.budget_ms();
    }
    assert_eq!(sum, 2285);
}

#[test]
fn gate5_rollback_acquires_disjoint_and_clears_cover_all() {
    let forwards = [
        ForwardStep::HwGateAllow,
        ForwardStep::AllocRootCaps,
        ForwardStep::AssignSor,
        ForwardStep::SinkPowerD0,
        ForwardStep::DpCtrlTrain,
        ForwardStep::ConfigStream,
        ForwardStep::RegisterPushBuffers,
        ForwardStep::AllocChannels,
        ForwardStep::AllocIsoResources,
        ForwardStep::ArmNotifiers,
        ForwardStep::PublishCore,
        ForwardStep::PublishWindow,
        ForwardStep::ArmHead,
        ForwardStep::SetVisible,
    ];
    // Every forward step acquires something; holdings are pairwise
    // disjoint (each resource has exactly one acquiring step).
    let mut union = 0u32;
    for f in forwards {
        let a = f.acquires();
        assert_ne!(a, 0, "{f:?} must acquire");
        assert_eq!(a & union, 0, "{f:?} acquires overlap an earlier step");
        union |= a;
    }
    // AllocIsoResources is the one multi-resource step (3 holdings).
    assert_eq!(ForwardStep::AllocIsoResources.acquires().count_ones(), 3);
    assert_eq!(
        ForwardStep::AllocIsoResources.acquires(),
        Resource::IsoCtxdma.bit() | Resource::NotifierDma.bit() | Resource::SurfacePin.bit()
    );
    assert_eq!(
        ForwardStep::HwGateAllow.acquires(),
        Resource::GateInProgress.bit()
    );
    assert_eq!(
        ForwardStep::DpCtrlTrain.acquires(),
        Resource::TrainedLink.bit()
    );

    // clears(): documented releases; union covers every acquired
    // resource exactly once across the undo steps.
    let undos = [
        UndoStep::DisarmVblankChain,
        UndoStep::MaskInterrupts,
        UndoStep::BlankHead,
        UndoStep::ProveQuiesce,
        UndoStep::TeardownEvoChannels,
        UndoStep::ReleasePushBuffers,
        UndoStep::FreeSurfacePin,
        UndoStep::FreeNotifierDma,
        UndoStep::FreeIsoCtxdma,
        UndoStep::FreeRootCaps,
        UndoStep::SorDpPowerDown,
        UndoStep::ClearDpConfigStream,
        UndoStep::ClearLinkConfig,
        UndoStep::AuxPowerD3,
        UndoStep::ReturnGateDeny,
        UndoStep::SealJournal,
    ];
    assert_eq!(UndoStep::MaskInterrupts.clears(), 0);
    assert_eq!(UndoStep::ProveQuiesce.clears(), 0);
    assert_eq!(UndoStep::SealJournal.clears(), 0);
    assert_eq!(
        UndoStep::DisarmVblankChain.clears(),
        Resource::HeadArmed.bit()
    );
    assert_eq!(UndoStep::BlankHead.clears(), Resource::Visible.bit());
    assert_eq!(
        UndoStep::TeardownEvoChannels.clears().count_ones(),
        4,
        "teardown releases channels+notifiers+core+window"
    );
    let mut cleared_union = 0u32;
    for u in undos {
        let c = u.clears();
        assert_eq!(c & cleared_union, 0, "{u:?} clears overlap an earlier step");
        cleared_union |= c;
    }
    assert_eq!(
        cleared_union, union,
        "undo must release exactly what forward acquired"
    );
}

#[test]
fn gate5_rollback_cpu_only_plan_filters_gpu_steps() {
    let mut plan = UndoPlan::empty();
    let steps = [
        UndoStep::BlankHead,           // GPU
        UndoStep::DisarmVblankChain,   // CPU-only
        UndoStep::TeardownEvoChannels, // GPU
        UndoStep::MaskInterrupts,      // GPU (masks HW interrupts)
        UndoStep::AuxPowerD3,          // GPU
        UndoStep::ReturnGateDeny,      // CPU-only
        UndoStep::SealJournal,         // CPU-only
    ];
    for (i, s) in steps.iter().enumerate() {
        plan.steps[i] = Some(*s);
    }
    plan.len = steps.len();
    let out = cpu_only_plan(&plan);
    // CPU-only steps are exactly Disarm/ReturnGateDeny/SealJournal
    // (requires_gpu): MaskInterrupts is LocalAlways-classed but still
    // touches hardware, so it is filtered out.
    assert_eq!(out.len, 3);
    assert_eq!(out.steps[0], Some(UndoStep::DisarmVblankChain));
    assert_eq!(out.steps[1], Some(UndoStep::ReturnGateDeny));
    assert_eq!(out.steps[2], Some(UndoStep::SealJournal));
    // Empty in -> empty out; all-GPU in -> empty out.
    assert_eq!(cpu_only_plan(&UndoPlan::empty()).len, 0);
    let mut gpu_only = UndoPlan::empty();
    gpu_only.steps[0] = Some(UndoStep::BlankHead);
    gpu_only.len = 1;
    assert_eq!(cpu_only_plan(&gpu_only).len, 0);
}

#[test]
fn head_readback_error_mapping_and_unknown_evidence() {
    for e in [
        ReadbackError::ShortBuffer,
        ReadbackError::BadCount,
        ReadbackError::BadDisplayCount,
    ] {
        assert_eq!(e.to_nv_status(), NvStatus::INVALID_ARGUMENT, "{e:?}");
    }
    assert_eq!(NvStatus::INVALID_ARGUMENT.0, 0x1f);

    let u = EvoHeadEvidence::unknown(7);
    assert_eq!(u.head, 7);
    assert_eq!(u.display_id, 0);
    assert_eq!(u.active, 0);
    assert_eq!(u.sor_index, 0xffff_ffff);
    assert_eq!(u.or_type, 0xffff_ffff);
    assert_eq!(u.protocol, 0xffff_ffff);
    assert_eq!(u.lane_count, 0);
    assert_eq!(u.link_bw, 0);
    assert_eq!(u.fec_enabled, 0);
    assert_eq!(u.scanline, 0xffff_ffff);
    assert_eq!(u.vblank, 0);
    assert_eq!(u.pixel_clock_khz, 0);
    assert_eq!(EvoHeadEvidence::unknown(u32::MAX).head, u32::MAX);
    assert_ne!(EvoHeadEvidence::unknown(0), EvoHeadEvidence::unknown(1));
}

fn mpo_caps(formats: u16, rotations: u8) -> MpoCaps {
    MpoCaps {
        max_planes: 3,
        max_upscale_num: 1,
        max_upscale_den: 1,
        max_downscale_num: 1,
        max_downscale_den: 1,
        max_pixel_clock_khz: 1_000_000,
        max_scanout_bits_per_second: 0,
        max_dirty_rects: 0,
        vrr: None,
        allow_ordered_overlap: false,
        supported_formats: formats,
        supported_rotations: rotations,
        hdr_supported: false,
        max_sdr_white_level_nits: 0,
    }
}

#[test]
fn mpo_supports_format_and_rotation_masks() {
    // Bit assignment is the documented caps-mask order: formats
    // Xrgb8888, Argb8888, Rgba1010102, Rgba16Float, Nv12, P010 at
    // bits 0..5; rotations Identity..Rotate270 at bits 0..3.
    let formats = [
        PixelFormat::Xrgb8888,
        PixelFormat::Argb8888,
        PixelFormat::Rgba1010102,
        PixelFormat::Rgba16Float,
        PixelFormat::Nv12,
        PixelFormat::P010,
    ];
    for mask in [0u16, 0x3f, 0x15, 0x2a, u16::MAX] {
        let caps = mpo_caps(mask, 0);
        for (i, f) in formats.iter().enumerate() {
            assert_eq!(
                caps.supports_format(*f),
                (mask >> i) & 1 == 1,
                "format {f:?} mask {mask:#x}"
            );
        }
    }
    let rotations = [
        Rotation::Identity,
        Rotation::Rotate90,
        Rotation::Rotate180,
        Rotation::Rotate270,
    ];
    for mask in [0u8, 0xf, 0xa, 0x5, u8::MAX] {
        let caps = mpo_caps(0, mask);
        for (i, r) in rotations.iter().enumerate() {
            assert_eq!(
                caps.supports_rotation(*r),
                (mask >> i) & 1 == 1,
                "rotation {r:?} mask {mask:#x}"
            );
        }
    }
}

#[test]
fn mst_rad_is_direct_iff_empty_path() {
    assert!(Rad::direct().is_direct());
    for len in 1..=MAX_RAD_NIBBLES {
        let mut nibbles = [0u8; MAX_RAD_NIBBLES];
        nibbles[0] = 9;
        let rad = Rad { nibbles, len };
        assert!(!rad.is_direct(), "len={len} must not be direct");
    }
    // Path contents are irrelevant when len == 0 (SST direct def).
    let rad = Rad {
        nibbles: [9u8; MAX_RAD_NIBBLES],
        len: 0,
    };
    assert!(rad.is_direct());
}
