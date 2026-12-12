use nv_win_core::gpu::display::evo_channel_model::{
    channel_handle, IsoCtxDma, NotifierCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM,
    NVC67D_CORE_CHANNEL_DMA, NVC67E_WINDOW_CHANNEL_DMA,
};
use nv_win_core::gpu::display::evo_core::{DpRate, FirstDpMode, TrainedDpLink};
use nv_win_core::gpu::display::evo_ctxdma_model::Gate5HandleMap;
use nv_win_core::gpu::display::evo_method_stream::{
    encode_runtime_request, DpProtocol, Route, RuntimeRequest, WindowOwnership, CORE_DWORDS,
    OWNER_DWORDS, WINDOW_DWORDS,
};
use nv_win_core::gpu::display::evo_update_sequence::{Step, SupervisorBackend};
use nv_win_core::gpu::display::present_model::{program_iso_params, PresentFormat};

fn edid_1080p60() -> [u8; 128] {
    let mut edid = [0u8; 128];
    edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    edid[24] = 2;
    edid[54..72].copy_from_slice(&[
        0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 88, 44, 0x45, 0, 0, 0, 0, 0, 0, 0x1e,
    ]);
    edid[127] = 0u8.wrapping_sub(edid[..127].iter().fold(0u8, |sum, n| sum.wrapping_add(*n)));
    edid
}

fn valid_request(edid: &[u8; 128]) -> RuntimeRequest<'_> {
    let link = TrainedDpLink {
        rate: DpRate::Hbr3,
        lanes: 4,
    };
    let iso = IsoCtxDma {
        handle: 0x1234,
        target: DMA_TARGET_VRAM,
        access: DMA_ACCESS_RDWR,
        start: 0,
        limit: 0xffff_ffff,
    };
    let handles = Gate5HandleMap {
        core_channel: channel_handle(NVC67D_CORE_CHANNEL_DMA, 0),
        window_channel: channel_handle(NVC67E_WINDOW_CHANNEL_DMA, 0),
        window_instance: 0,
        core_sync: NotifierCtxDma::for_slot(0x2345, 0x4000, 0).unwrap(),
        core_record: 2,
        window_sync: NotifierCtxDma::for_slot(0x3456, 0x5000, 0).unwrap(),
        window_record: 3,
        iso,
    };
    RuntimeRequest {
        edid,
        mode: FirstDpMode::from_edid(edid, link).unwrap(),
        route: Route {
            display_id: 0x800,
            head: 0,
            sor: 0,
            window: 0,
            protocol: DpProtocol::A,
            window_ownership: WindowOwnership::Unassigned,
        },
        trained_link: link,
        surface: program_iso_params(iso.handle, 0x20_0000, 7680, 1920, PresentFormat::X8R8G8B8)
            .unwrap(),
        handle_map: handles,
    }
}

#[test]
fn runtime_request_validates_real_resource_map_and_starts_owner_sequence() {
    let edid = edid_1080p60();
    let request = valid_request(&edid);
    let mut owner = [0xaaaa_aaaa; OWNER_DWORDS];
    let mut core = [0xaaaa_aaaa; CORE_DWORDS];
    let mut window = [0xaaaa_aaaa; WINDOW_DWORDS];
    let plan = encode_runtime_request(
        &request,
        SupervisorBackend::RmInternal,
        &mut owner,
        &mut core,
        &mut window,
    )
    .unwrap();
    assert_eq!(plan.owner_dwords, OWNER_DWORDS);
    assert_eq!(plan.updates.step(), Step::ArmOwnershipNotifier);
    assert_ne!(owner, [0xaaaa_aaaa; OWNER_DWORDS]);
    assert_ne!(core, [0xaaaa_aaaa; CORE_DWORDS]);
    assert_ne!(window, [0xaaaa_aaaa; WINDOW_DWORDS]);
}

#[test]
fn invalid_or_partial_runtime_requests_never_emit_method_words() {
    let edid = edid_1080p60();
    let base = valid_request(&edid);
    for case in 0..64u32 {
        let mut request = base;
        match case % 8 {
            0 => request.handle_map.core_channel ^= case + 1,
            1 => request.handle_map.window_channel ^= case + 1,
            2 => request.handle_map.core_sync.handle = 0,
            3 => request.handle_map.window_sync.handle = 0,
            4 => request.handle_map.iso.handle = 0,
            5 => request.handle_map.window_instance = 1 + case,
            6 => request.route.head = 8,
            _ => request.surface.ctx_dma ^= case + 1,
        }
        let mut owner = [0xa5a5_a5a5; OWNER_DWORDS];
        let mut core = [0xa5a5_a5a5; CORE_DWORDS];
        let mut window = [0xa5a5_a5a5; WINDOW_DWORDS];
        assert!(encode_runtime_request(
            &request,
            SupervisorBackend::RmInternal,
            &mut owner,
            &mut core,
            &mut window,
        )
        .is_err());
        assert_eq!(owner, [0xa5a5_a5a5; OWNER_DWORDS], "case {case}");
        assert_eq!(core, [0xa5a5_a5a5; CORE_DWORDS], "case {case}");
        assert_eq!(window, [0xa5a5_a5a5; WINDOW_DWORDS], "case {case}");
    }
}

#[test]
fn edid_mode_mismatch_and_short_buffers_never_emit_words() {
    let edid = edid_1080p60();
    let mut request = valid_request(&edid);
    request.mode.timing.pixel_clock_khz += 1;
    let mut owner = [0x5a5a_5a5a; OWNER_DWORDS];
    let mut core = [0x5a5a_5a5a; CORE_DWORDS];
    let mut window = [0x5a5a_5a5a; WINDOW_DWORDS];
    assert!(encode_runtime_request(
        &request,
        SupervisorBackend::RmInternal,
        &mut owner,
        &mut core,
        &mut window,
    )
    .is_err());
    assert_eq!(owner, [0x5a5a_5a5a; OWNER_DWORDS]);
    assert_eq!(core, [0x5a5a_5a5a; CORE_DWORDS]);
    assert_eq!(window, [0x5a5a_5a5a; WINDOW_DWORDS]);

    request = valid_request(&edid);
    let mut short_core = [0xdead_beef; CORE_DWORDS - 1];
    assert!(encode_runtime_request(
        &request,
        SupervisorBackend::RmInternal,
        &mut owner,
        &mut short_core,
        &mut window,
    )
    .is_err());
    assert_eq!(owner, [0x5a5a_5a5a; OWNER_DWORDS]);
    assert_eq!(short_core, [0xdead_beef; CORE_DWORDS - 1]);
    assert_eq!(window, [0x5a5a_5a5a; WINDOW_DWORDS]);
}

#[test]
fn typed_runtime_request_matches_first_modeset_planner_batches() {
    use nv_win_core::gpu::display::dp_link_model::LinkRate;
    use nv_win_core::gpu::display::first_modeset_model::{
        canonical_panel_edid, run_modeset, ModesetConfig, ScriptedSink, TraceAction,
    };

    let cfg = ModesetConfig::panel_opted_in();
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    let trained_link = TrainedDpLink {
        rate: DpRate::Hbr2,
        lanes: 1,
    };
    let iso = IsoCtxDma::whole_vram(cfg.context_dma_iso, 0x1_0000_0000).unwrap();
    let surface = program_iso_params(
        iso.handle,
        cfg.surface_gpu_va - cfg.context_dma_base,
        cfg.surface_pitch_bytes,
        1920,
        PresentFormat::X8R8G8B8,
    )
    .unwrap();
    let route = Route {
        display_id: cfg.display_id,
        head: cfg.head as u8,
        sor: cfg.sor,
        window: cfg.window,
        protocol: DpProtocol::A,
        window_ownership: WindowOwnership::Unassigned,
    };
    let request = RuntimeRequest {
        edid: &edid,
        mode: FirstDpMode::from_edid(&edid, trained_link).unwrap(),
        route,
        trained_link,
        surface,
        handle_map: Gate5HandleMap {
            core_channel: channel_handle(NVC67D_CORE_CHANNEL_DMA, 0),
            window_channel: channel_handle(NVC67E_WINDOW_CHANNEL_DMA, 0),
            window_instance: u32::from(cfg.window),
            core_sync: NotifierCtxDma::for_slot(0x1001, 0x20_0000, 0).unwrap(),
            core_record: 0,
            window_sync: NotifierCtxDma::for_slot(0x1002, 0x20_1000, 0).unwrap(),
            window_record: 0,
            iso,
        },
    };

    let mut runtime_owner = [0u32; OWNER_DWORDS];
    let mut runtime_core = [0u32; CORE_DWORDS];
    let mut runtime_window = [0u32; WINDOW_DWORDS];
    let runtime_plan = encode_runtime_request(
        &request,
        SupervisorBackend::RmInternal,
        &mut runtime_owner,
        &mut runtime_core,
        &mut runtime_window,
    )
    .unwrap();

    assert_eq!(runtime_plan.owner_dwords, OWNER_DWORDS);
    assert_eq!(runtime_plan.updates.step(), Step::ArmOwnershipNotifier);

    let rehearsal = run_modeset(&cfg, &ScriptedSink::success());
    assert_eq!(
        rehearsal.outcome,
        nv_win_core::gpu::display::first_modeset_model::Outcome::Complete
    );
    assert_eq!(rehearsal.trained.unwrap().rate, LinkRate::Hbr2);
    assert_eq!(rehearsal.trained.unwrap().lanes, 1);
    let picked = rehearsal.mode.unwrap();
    assert_eq!(
        (picked.width, picked.height, picked.pixel_clock_khz),
        (1920, 1080, 148_500)
    );
    assert_eq!(request.mode.timing.total_width, 2200);
    assert_eq!(request.mode.timing.total_height, 1125);
    let stream_trace = (0..rehearsal.trace.len)
        .filter_map(|index| rehearsal.trace.get(index))
        .find(|step| step.action == TraceAction::EvoPlanScanout)
        .unwrap();
    // Both paths share encode_1080p60; this checks typed-request plumbing
    // against the rehearsal trace, not an independent correctness oracle.
    assert_eq!(dword_digest(&runtime_core), stream_trace.detail);
    assert_eq!(dword_digest(&runtime_window), stream_trace.expected);
}

fn dword_digest(words: &[u32]) -> u32 {
    words
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .fold(0x811c_9dc5u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
}
