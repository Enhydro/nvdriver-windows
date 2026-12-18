use super::config::{FaultPoint, ModesetConfig};
use super::e2e_types::{
    arch_for_bind, e2e_fail, prefix_with, E2eOutcome, E2ePartial, E2eStage, FullLadderReport,
};
use super::gate_ladder::count_notify_ops;
use super::report::rate_code;
use super::sink::{canonical_panel_edid, put_u32_le, ScriptedSink};
use super::types::{GATE_SLOT, TARGET_HEIGHT, TARGET_WIDTH};
use crate::gpu::display::dp_link_model;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::gpu::display::dp_stream_params::compute_dp_stream_watermark;
use crate::gpu::display::dp_stream_params::DpStreamTiming;
use crate::gpu::display::dp_train_sequence;
use crate::gpu::display::dp_train_sequence::TrainConfig;
use crate::gpu::display::dp_train_sequence::TrainInputs;
use crate::gpu::display::dp_train_sequence::TrainStep;
use crate::gpu::display::evo_channel_model::IsoCtxDma;
use crate::gpu::display::evo_channel_model::NotifierCtxDma;
use crate::gpu::display::evo_core::DpRate;
use crate::gpu::display::evo_core::TrainedDpLink;
use crate::gpu::display::evo_method_stream;
use crate::gpu::display::evo_method_stream::DpProtocol;
use crate::gpu::display::evo_method_stream::FirstModeset as StreamFirstModeset;
use crate::gpu::display::evo_method_stream::NotifierSlot as StreamNotifier;
use crate::gpu::display::evo_method_stream::Route;
use crate::gpu::display::evo_method_stream::WindowOwnership;
use crate::gpu::display::gate5_rm_sequence_model;
use crate::gpu::display::gate5_rm_sequence_model::DpConfigStreamParams;
use crate::gpu::display::gate5_rm_sequence_model::Gate as RmGate;
use crate::gpu::display::gate5_rm_sequence_model::SequenceInputs;
use crate::gpu::display::gate5_rm_sequence_model::SupervisorMode;
use crate::gpu::display::gate5_rm_sequence_model::TrainType;
use crate::gpu::display::gate5_rollback_model::ForwardStep;
use crate::gpu::display::present_model::FlipRequest;
use crate::gpu::display::present_model::InterruptKind;
use crate::gpu::display::present_model::PresentFormat;
use crate::gpu::display::vblank_notify_model::NotifyOp;
use crate::gpu::display::vblank_notify_model::VblankNotifyChain;
use crate::gpu::vram_vaspace_model::AllocationHandle;
use crate::gpu::vram_vaspace_model::PhysicalSegmentKind;
use crate::gpu::vram_vaspace_model::ScanoutAlloc;
use crate::gpu::vram_vaspace_model::ScanoutGeometry;
use crate::gpu::vram_vaspace_model::ScanoutLayout;
use crate::hw_gate;
use crate::hw_gate::GateDecision;
use crate::hw_gate::GateInputs;

/// Full ladder e2e on the merged G5 builders. `fail_at` injects one
/// deterministic failure; natural sink/config failures surface at the
/// same stages. Gate 4a here is AUX-only and deny-only: AUX sink writes
/// cannot train the source transmitter — true training is the RM
/// `DpCtrlTrain` step inside gate 5 (G5-3), gated at `RmGate::Gate5`.
pub fn run_full_ladder_e2e(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    fail_at: Option<E2eStage>,
) -> FullLadderReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_full_ladder_e2e_with_edid(cfg, sink, &edid, fail_at)
}

/// Full ladder e2e against a caller-supplied EDID buffer.
pub fn run_full_ladder_e2e_with_edid(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
    fail_at: Option<E2eStage>,
) -> FullLadderReport {
    run_e2e_inner(cfg, sink, edid_bytes, fail_at, false)
}

/// Gate-5a-only variant (G5-3c `GateTier::Gate5aRm`): RM-only link
/// bring-up that stops after `VerifyLinkConfig` — no EVO allocation,
/// kick, or UPDATE is reached (asserted by zero dword fields).
pub fn run_gate5a_only(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    fail_at: Option<E2eStage>,
) -> FullLadderReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_e2e_inner(cfg, sink, &edid, fail_at, true)
}

fn run_e2e_inner(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
    fail_at: Option<E2eStage>,
    stop_after_verify: bool,
) -> FullLadderReport {
    // ---- Step 0 (G5-6b order): hw_gate BEFORE any mutating stage.
    // No opt-in (or injected deny) completes zero mutating steps.
    let gate = hw_gate::evaluate_gate(&GateInputs {
        opt_in_present: cfg.opt_in_present
            && cfg.fault != FaultPoint::HwGateDeny
            && fail_at != Some(E2eStage::HwGateDeny),
        boot_kicks: cfg.boot_kicks,
        prev_boot_abrupt: cfg.prev_boot_abrupt,
        ack_crash: cfg.ack_crash,
        requested_gate: GATE_SLOT,
    });
    if !matches!(gate.decision, GateDecision::Allow) {
        return e2e_fail(
            E2eStage::HwGateDeny,
            ForwardStep::HwGateAllow,
            0,
            E2ePartial {
                aux_ok: false,
                rm_plan_len: 0,
                rm_idx: None,
                trained: None,
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }
    let mut prefix: u16 = ForwardStep::HwGateAllow.bit();

    // Invalid head fails closed (never silently retargets to head 0).
    let head8 = match u8::try_from(cfg.head) {
        Ok(h) if h < crate::gpu::display::vblank_notify_model::MAX_VBLANK_HEADS => h,
        _ => {
            return e2e_fail(
                E2eStage::HwVblank,
                ForwardStep::ArmHead,
                prefix,
                E2ePartial {
                    aux_ok: false,
                    rm_plan_len: 0,
                    rm_idx: None,
                    trained: None,
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    // ---- Stage Aux (gate 4a, deny-only): sink-side probe only. AUX
    // completion sets NO RM forward bits (the probe is not AssignSor,
    // sink-power RM, or DP training — those are gate-5 RM steps).
    let read_fails = sink.read_fails() || cfg.fault == FaultPoint::AuxTimeout;
    let write_fails = sink.write_fails()
        || cfg.fault == FaultPoint::AuxTimeout
        || cfg.fault == FaultPoint::AuxNack;
    if read_fails || write_fails || fail_at == Some(E2eStage::Aux) {
        return e2e_fail(
            E2eStage::Aux,
            ForwardStep::SinkPowerD0,
            prefix,
            E2ePartial {
                aux_ok: false,
                rm_plan_len: 0,
                rm_idx: None,
                trained: None,
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }

    // Trained config: first planner-ladder config (in plan order) the
    // sink trains at with payload fit. AUX alone never produces this —
    // the RM DpCtrlTrain step below is what trains the transmitter.
    let trained = {
        let inputs = TrainInputs {
            subdevice: cfg.subdevice,
            display_id: cfg.display_id,
            pixel_clock_khz: 148_500,
            bpp: cfg.bpp,
            caps: cfg.caps,
        };
        let mut found: Option<TrainConfig> = None;
        if let Ok(plan) = dp_train_sequence::dp_train_sequence(&inputs) {
            let mut i = 0;
            while i < plan.len {
                if let Some(Some(TrainStep::DpCtrlSetLink { rate, lanes, fec })) = plan.steps.get(i)
                {
                    let cand = TrainConfig {
                        rate: *rate,
                        lanes: *lanes,
                        fec: *fec,
                    };
                    if sink.cr_done(cand.rate)
                        && sink.eq_done(cand.rate)
                        && sink.link_config_readback(cand) == cand
                        && dp_train_sequence::effective_available(cand.rate, cand.lanes, cand.fec)
                            >= dp_link_model::required_mbps(148_500, cfg.bpp)
                    {
                        found = Some(cand);
                        break;
                    }
                }
                i += 1;
            }
        }
        found
    };
    let trained = match trained {
        Some(c) => c,
        None => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::DpCtrlTrain,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: 0,
                    rm_idx: None,
                    trained: None,
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    // ---- Stage RmTrain (gate 5, G5-3c): source-side RM sequence on
    // the GSP-RM options path (no serializer MAIN_LINK_CTRL bracket).
    let seq_inputs = SequenceInputs {
        display_id: cfg.display_id,
        supported_mask: cfg.display_id,
        dfp_signal: gate5_rm_sequence_model::DFP_SIGNAL_DP,
        num_heads: 4,
        num_sors: 4,
        lane_count: u32::from(trained.lanes),
        link_bw: rate_code(trained.rate),
        head_idx: u32::from(head8),
        head_active: false,
        sor_number: 0,
        gcp_packet: [0; gate5_rm_sequence_model::MAX_OD_PACKET],
        avi_packet: [0; gate5_rm_sequence_model::MAX_OD_PACKET],
        supervisor: SupervisorMode::FullRmInternal,
        // Honest values for this sink: the AUX probe already powered the
        // sink D0, FEC follows the caps intersection, post-LT adjust is
        // UNVERIFIED for this sink (false), first training is Normal.
        sink_power_on_before_lt: false,
        fec_requested: cfg.caps.fec,
        post_lt_adjust_supported: false,
        train_type: TrainType::Normal,
    };
    let rm_plan = match gate5_rm_sequence_model::plan_sequence_with_options(
        &seq_inputs,
        &gate5_rm_sequence_model::SequenceOptions::GSP_RM,
    ) {
        Ok(p) => p,
        Err(_) => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::DpCtrlTrain,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: 0,
                    rm_idx: None,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };
    // RM allocations + SOR assignment complete before training.
    prefix = prefix_with(prefix, ForwardStep::AllocRootCaps);
    prefix = prefix_with(prefix, ForwardStep::AssignSor);
    let rm_idx = rm_plan.index_of(gate5_rm_sequence_model::StepKind::DpCtrlTrain);
    let train_at_gate5 = match rm_idx {
        Some(i) => match rm_plan.steps.get(i) {
            Some(s) => {
                s.min_gate() == RmGate::Gate5
                    && !gate5_rm_sequence_model::can_issue_at(s.kind, RmGate::Gate4a)
            }
            None => false,
        },
        None => false,
    };
    let rm_trained = train_at_gate5
        && sink.cr_done(trained.rate)
        && sink.eq_done(trained.rate)
        && sink.link_config_readback(trained) == trained
        && gate5_rm_sequence_model::dp_ctrl_err_clean(0);
    if !rm_trained || fail_at == Some(E2eStage::RmTrain) {
        return e2e_fail(
            E2eStage::RmTrain,
            ForwardStep::DpCtrlTrain,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }
    prefix = prefix_with(prefix, ForwardStep::DpCtrlTrain);
    prefix = prefix_with(prefix, ForwardStep::ConfigStream);

    // Route glue (Y5) resolved from the ASSIGN_SOR readback fixture so
    // DP_CONFIG_STREAM carries the assigned SOR/link (never cfg.sor
    // directly). sor_links are the OR-link fixture (all DP-A).
    let mut assign_rb = [0u8; gate5_rm_sequence_model::DfpAssignSorParams::SIZE];
    let sor_slot = 40usize.saturating_add(usize::from(cfg.sor).saturating_mul(8));
    let _ = put_u32_le(&mut assign_rb, sor_slot, cfg.display_id);
    let _ = put_u32_le(
        &mut assign_rb,
        sor_slot.saturating_add(4),
        gate5_rm_sequence_model::SOR_TYPE_SINGLE,
    );
    let (route_sor, route_protocol) = match gate5_rm_sequence_model::route_sor_and_protocol(
        &assign_rb,
        cfg.display_id,
        &[1, 1, 1, 1],
    ) {
        Ok(v) => v,
        Err(_) => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::ConfigStream,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: rm_plan.len,
                    rm_idx,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    // G5-3e: compute SST stream params (nouveau watermark math) and
    // apply them to the DP_CONFIG_STREAM params; encoded words at
    // offsets 24 (hBlankSym) / 28 (vBlankSym) / 76 (waterMark) must
    // match the computed values end-to-end.
    let stream_timing = DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: TARGET_WIDTH,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let link_hz_per_lane = u64::from(trained.rate.raw_mbps_per_lane()).saturating_mul(100_000); // nouveau minRate: raw Mb/s * 1e5 = symbols/s
    let stream_words = match compute_dp_stream_watermark(
        &stream_timing,
        link_hz_per_lane,
        u32::from(trained.lanes),
    ) {
        Ok(sp) => {
            let mut params = DpConfigStreamParams::sst_default(
                u32::from(head8),
                u32::from(route_sor),
                route_protocol == DpProtocol::B,
            );
            params.apply_stream_params(&sp);
            let mut buf = [0u8; DpConfigStreamParams::SIZE];
            params.encode(&mut buf);
            let h_ok = u32_at_le(&buf, 24) == sp.h_blank_sym;
            let v_ok = u32_at_le(&buf, 28) == sp.v_blank_sym;
            let w_ok = u32_at_le(&buf, 76) == sp.watermark;
            if !(h_ok && v_ok && w_ok) {
                return e2e_fail(
                    E2eStage::RmTrain,
                    ForwardStep::ConfigStream,
                    prefix,
                    E2ePartial {
                        aux_ok: true,
                        rm_plan_len: rm_plan.len,
                        rm_idx,
                        trained: Some(trained),
                        owner: 0,
                        core: 0,
                        window: 0,
                        finished: None,
                    },
                );
            }
            (sp.watermark, sp.h_blank_sym, sp.v_blank_sym)
        }
        Err(_) => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::ConfigStream,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: rm_plan.len,
                    rm_idx,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    if stop_after_verify {
        // Gate-5a-only stop: RM link verified, zero EVO emitted.
        return FullLadderReport {
            outcome: E2eOutcome::Complete,
            aux_probe_ok: true,
            rm_plan_len: rm_plan.len,
            rm_train_step_idx: rm_idx,
            trained: Some(trained),
            owner_dwords: 0,
            core_dwords: 0,
            window_dwords: 0,
            updates_finished: None,
            notify_ops: 0,
            flip_completed: false,
            stream_watermark: stream_words.0,
            stream_hblank_sym: stream_words.1,
            stream_vblank_sym: stream_words.2,
            completed_mask: prefix,
            rollback: None,
            gate_deny_after: false,
        };
    }

    // ---- Stage ScanoutBind (G5-5): geometry + placement + session.
    let geometry = ScanoutGeometry {
        width: TARGET_WIDTH,
        height: TARGET_HEIGHT,
        bytes_per_pixel: 4,
        pitch_bytes: cfg.surface_pitch_bytes,
        layout: ScanoutLayout::Pitch,
    };
    let handle = AllocationHandle {
        id: 1,
        kind: PhysicalSegmentKind::VramVisible,
        base: cfg.surface_gpu_va,
        size: u64::from(cfg.surface_pitch_bytes) * u64::from(TARGET_HEIGHT),
        pinned: true,
        evictable: false,
    };
    let bind_ok = ScanoutAlloc::bind(arch_for_bind(cfg.generation), &handle, geometry).is_ok();
    let mut session =
        crate::gpu::display::present_model::ScanoutSession::new(cfg.display_id, 2200, 1125, 1080);
    let session_ok = bind_ok
        && session.commit(0).is_ok()
        && session.note_resident(0, true).is_ok()
        && session.set_address(0, 0, cfg.surface_gpu_va).is_ok();
    if !session_ok || fail_at == Some(E2eStage::ScanoutBind) {
        return e2e_fail(
            E2eStage::ScanoutBind,
            ForwardStep::AllocIsoResources,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }
    prefix = prefix_with(prefix, ForwardStep::AllocIsoResources);
    prefix = prefix_with(prefix, ForwardStep::RegisterPushBuffers);
    prefix = prefix_with(prefix, ForwardStep::AllocChannels);

    // ---- Stage MethodEncode (G5-2): real EVO method streams, routed
    // by the ASSIGN_SOR glue resolved above (route_sor/route_protocol).
    let stream_rate = match trained.rate {
        LinkRate::Rbr => Some(DpRate::Rbr),
        LinkRate::Hbr2 => Some(DpRate::Hbr2),
        LinkRate::Hbr3 => Some(DpRate::Hbr3),
        LinkRate::Hbr => None,
    };
    let mut owner_words = [0u32; evo_method_stream::OWNER_DWORDS];
    let mut core_words = [0u32; evo_method_stream::CORE_DWORDS];
    let mut window_words = [0u32; evo_method_stream::WINDOW_DWORDS];
    // G5-1/G5-2 unified descriptors: ISO program resolved from the
    // surface offset/pitch/format contract, whole-VRAM ISO ctx-dma from
    // the channel model, notifier slots bound via NotifierCtxDma.
    let surface_dma = IsoCtxDma::whole_vram(cfg.context_dma_iso, 0x1_0000_0000);
    let iso_program = crate::gpu::display::present_model::program_iso_params(
        cfg.context_dma_iso,
        cfg.surface_gpu_va.saturating_sub(cfg.context_dma_base),
        cfg.surface_pitch_bytes,
        1920,
        PresentFormat::X8R8G8B8,
    );
    let core_notifier_dma = NotifierCtxDma::for_slot(0x1001, 0x20_0000, 0);
    let window_notifier_dma = NotifierCtxDma::for_slot(0x1002, 0x20_1000, 0);
    let encoded = match (
        stream_rate,
        surface_dma,
        iso_program,
        core_notifier_dma,
        window_notifier_dma,
    ) {
        (Some(rate), Some(surface_dma), Ok(iso_program), Some(core_dma), Some(window_dma)) => {
            let stream_cfg = StreamFirstModeset {
                route: Route {
                    display_id: cfg.display_id,
                    head: head8,
                    sor: route_sor,
                    window: cfg.window,
                    protocol: route_protocol,
                    window_ownership: WindowOwnership::Unassigned,
                },
                trained_link: TrainedDpLink {
                    rate,
                    lanes: trained.lanes,
                },
                surface: iso_program,
                surface_dma,
                core_notifier: StreamNotifier {
                    dma: core_dma,
                    record_index: 0,
                },
                window_notifier: StreamNotifier {
                    dma: window_dma,
                    record_index: 0,
                },
            };
            evo_method_stream::encode_1080p60(
                &stream_cfg,
                edid_bytes,
                &mut owner_words,
                &mut core_words,
                &mut window_words,
            )
        }
        _ => Err(evo_method_stream::BuildError::InvalidRoute),
    };
    let owner_len = match encoded {
        Ok(n) => n,
        Err(_) => {
            return e2e_fail(
                E2eStage::MethodEncode,
                ForwardStep::ArmNotifiers,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: rm_plan.len,
                    rm_idx,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };
    if fail_at == Some(E2eStage::MethodEncode) {
        return e2e_fail(
            E2eStage::MethodEncode,
            ForwardStep::ArmNotifiers,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished: None,
            },
        );
    }
    prefix = prefix_with(prefix, ForwardStep::ArmNotifiers);
    prefix = prefix_with(prefix, ForwardStep::PublishCore);
    prefix = prefix_with(prefix, ForwardStep::PublishWindow);

    // Notifier memory (real snapshot words, not method words): arm both
    // slots, then the simulated hardware writes FINISHED records after
    // the UPDATE publish. updates_finished over NOTIFIER memory must be
    // proven before the head is armed (Y4).
    let mut core_mem = [0u32; 4];
    let mut window_mem = [0u32; 4];
    let _ = crate::gpu::display::evo_notifier::arm_notifier(&mut core_mem);
    let _ = crate::gpu::display::evo_notifier::arm_notifier(&mut window_mem);
    if fail_at != Some(E2eStage::HwVblank) {
        finish_notifier(&mut core_mem);
        finish_notifier(&mut window_mem);
    }
    let finished = evo_method_stream::updates_finished(&core_mem, &window_mem).ok();
    if finished != Some(true) || fail_at == Some(E2eStage::HwVblank) {
        return e2e_fail(
            E2eStage::HwVblank,
            ForwardStep::ArmHead,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished,
            },
        );
    }

    // ---- Stage HwVblank+FlipLatch (G5-4): armed head is the only source.
    let mut chain = VblankNotifyChain::new(cfg.display_id, 2200, 1125, 1080);
    // Arm, then mark running from the latched CORE head state (the ISR
    // observes AWAKE only after the EVO UPDATE above actually publishes).
    let armed = finished == Some(true)
        && chain.arm_head(head8).is_ok()
        && chain.set_head_running(head8, true).is_ok();
    if armed {
        prefix = prefix_with(prefix, ForwardStep::ArmHead);
    }
    chain.control_interrupt(InterruptKind::CrtcVsync, true);
    let queued = chain
        .queue_flip(FlipRequest {
            present_id: cfg.present_id,
            address: cfg.surface_gpu_va,
            segment: 0,
            pitch_bytes: cfg.surface_pitch_bytes,
            format: PresentFormat::X8R8G8B8,
        })
        .is_ok();
    // G5-4 fast path: ISR-latched address must match before any counter
    // advances. FlipLatch injection corrupts the latch address.
    let hw_addr = if fail_at == Some(E2eStage::FlipLatch) {
        cfg.surface_gpu_va ^ 0x1000
    } else {
        cfg.surface_gpu_va
    };
    let plan = if armed && queued {
        chain.hardware_vblank_proven(
            head8,
            hw_addr,
            crate::gpu::display::evo_notifier::NotifierClass::C67dCore,
            &core_mem,
        )
    } else {
        Err(crate::gpu::display::vblank_notify_model::ChainError::NoVblankSource)
    };
    let (notify_ops, flip_done) = match &plan {
        Ok(pl) => {
            let mut done = false;
            let mut i = 0;
            while i < pl.len {
                if let Some(Some(NotifyOp::CompleteFlip { .. })) = pl.ops.get(i) {
                    done = true;
                }
                i += 1;
            }
            (count_notify_ops(pl), done)
        }
        Err(_) => (0, false),
    };
    if !flip_done {
        return e2e_fail(
            E2eStage::FlipLatch,
            ForwardStep::SetVisible,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished,
            },
        );
    }
    // Latch mismatch probe: the hw-latched address must equal programmed.
    let latch_ok = chain.report_hw_latch(cfg.surface_gpu_va).is_ok();
    let visible_ok = latch_ok && session.set_visibility(0, true).is_ok();
    if !visible_ok {
        return e2e_fail(
            E2eStage::FlipLatch,
            ForwardStep::SetVisible,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished,
            },
        );
    }
    // SetVisible completes the forward prefix; nothing follows it.
    prefix = prefix_with(prefix, ForwardStep::SetVisible);

    FullLadderReport {
        outcome: E2eOutcome::Complete,
        aux_probe_ok: true,
        rm_plan_len: rm_plan.len,
        rm_train_step_idx: rm_idx,
        trained: Some(trained),
        owner_dwords: owner_len,
        core_dwords: evo_method_stream::CORE_DWORDS,
        window_dwords: evo_method_stream::WINDOW_DWORDS,
        updates_finished: finished,
        notify_ops,
        flip_completed: true,
        stream_watermark: stream_words.0,
        stream_hblank_sym: stream_words.1,
        stream_vblank_sym: stream_words.2,
        completed_mask: prefix,
        rollback: None,
        gate_deny_after: false,
    }
}

fn u32_at_le(bytes: &[u8], off: usize) -> u32 {
    match bytes.get(off..off.saturating_add(4)) {
        Some(s) => match <[u8; 4]>::try_from(s) {
            Ok(a) => u32::from_le_bytes(a),
            Err(_) => 0,
        },
        None => 0,
    }
}

/// Simulated hardware notifier completion record (status FINISHED=2 in
/// bits 31:30, field+immediate bits 8/9, present count 1) — the words
/// the engine writes into notifier memory after an UPDATE publishes.
fn finish_notifier(mem: &mut [u32; 4]) {
    if let Some(w) = mem.first_chunk_mut::<4>() {
        w[0] = 0x8000_0301;
        w[1] = 1;
        w[2] = 0x1000;
        w[3] = 0;
    }
}
