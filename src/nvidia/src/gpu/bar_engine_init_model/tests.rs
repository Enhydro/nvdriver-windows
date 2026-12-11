use super::*;
use crate::gpu::power_lifecycle_model::LifecyclePlan;

fn legacy_engines() -> [EngineResetRequest; 4] {
    // Placeholder nonzero masks: the legacy path ignores them and resolves
    // via `verified_legacy_mask` instead.
    [
        EngineResetRequest::new(EngineId::Pgraph, 0x1).unwrap(),
        EngineResetRequest::new(EngineId::Fifo, 0x1).unwrap(),
        EngineResetRequest::new(EngineId::Disp, 0x1).unwrap(),
        EngineResetRequest::new(EngineId::Timer, 0x1).unwrap(),
    ]
}

fn ampere_engines() -> [EngineResetRequest; 5] {
    [
        EngineResetRequest::new(EngineId::Pgraph, 0x0000_0001).unwrap(),
        EngineResetRequest::new(EngineId::Ce(0), 0x0000_0002).unwrap(),
        EngineResetRequest::new(EngineId::Nvdec, 0x0000_0004).unwrap(),
        EngineResetRequest::new(EngineId::Nvenc, 0x0000_0008).unwrap(),
        EngineResetRequest::new(EngineId::Gsp, 0x0000_0010).unwrap(),
    ]
}

#[test]
fn pmc_register_selection_per_arch() {
    assert_eq!(
        PmcRegister::for_arch(ArchFamily::Pascal),
        PmcRegister::Legacy
    );
    assert_eq!(
        PmcRegister::for_arch(ArchFamily::Turing),
        PmcRegister::Legacy
    );
    assert_eq!(
        PmcRegister::for_arch(ArchFamily::Ampere),
        PmcRegister::DeviceEnable
    );
    assert_eq!(
        PmcRegister::for_arch(ArchFamily::Blackwell2),
        PmcRegister::DeviceEnable
    );
    assert_eq!(PmcRegister::Legacy.addr(), NV_PMC_ENABLE);
    assert_eq!(PmcRegister::DeviceEnable.addr(), NV_PMC_DEVICE_ENABLE);
    assert_eq!(NV_PMC_ENABLE, 0x200);
    assert_eq!(NV_PMC_DEVICE_ENABLE, 0x600);
}

#[test]
fn legacy_masks_match_open_source_values() {
    // gk104.c:35-47 / gp100.c:30,40 / gf100.c:44 verified values.
    assert_eq!(verified_legacy_mask(EngineId::Pgraph).unwrap(), 0x1000);
    assert_eq!(verified_legacy_mask(EngineId::Fifo).unwrap(), 0x0100);
    assert_eq!(verified_legacy_mask(EngineId::Disp).unwrap(), 0x0400_0000);
    assert_eq!(verified_legacy_mask(EngineId::Timer).unwrap(), 0x0010_0000);
    assert_eq!(verified_legacy_mask(EngineId::Bus).unwrap(), 0x1000_0000);
    assert_eq!(verified_legacy_mask(EngineId::Fb).unwrap(), 0x0800_2000);
    assert_eq!(verified_legacy_mask(EngineId::Ltc).unwrap(), 0x0200_0000);
    assert_eq!(verified_legacy_mask(EngineId::Pmu).unwrap(), 0x0100_0000);
    // No verified legacy mask in the inspected sources: fail closed.
    assert_eq!(
        verified_legacy_mask(EngineId::Ce(0)),
        Err(BarError::UnknownEngine)
    );
    assert_eq!(
        verified_legacy_mask(EngineId::Gsp),
        Err(BarError::UnknownEngine)
    );
    assert_eq!(
        verified_legacy_mask(EngineId::Nvdec),
        Err(BarError::UnknownEngine)
    );
}

#[test]
fn reset_request_validation() {
    assert_eq!(
        EngineResetRequest::new(EngineId::Pgraph, 0),
        Err(BarError::MissingMask)
    );
    assert_eq!(
        EngineResetRequest::new(EngineId::Ce(10), 0x1),
        Err(BarError::InvalidArgument)
    );
    assert!(EngineResetRequest::new(EngineId::Ce(9), 0x1).is_ok());
    // Legacy path ignores the caller mask and uses verified masks.
    let legacy = EngineResetRequest::new(EngineId::Pgraph, 0);
    assert!(legacy.is_err());
    let legacy_ok = EngineResetRequest {
        engine: EngineId::Pgraph,
        device_enable_mask: 0xdead,
    };
    assert_eq!(
        resolve_engine_mask(ArchFamily::Pascal, legacy_ok).unwrap(),
        0x1000
    );
    // Ampere path requires the caller mask.
    let ampere = EngineResetRequest::new(EngineId::Nvdec, 0x4).unwrap();
    assert_eq!(
        resolve_engine_mask(ArchFamily::Ampere, ampere).unwrap(),
        0x4
    );
}

#[test]
fn cold_boot_plan_shape_differs_per_arch() {
    let legacy = legacy_engines();
    let mut plan = BarInitPlan::empty();
    plan_cold_boot(ArchFamily::Turing, &legacy, &mut plan).unwrap();
    // enable-all + readback, 4 engines x 6 steps, timer verify.
    assert_eq!(plan.len, 2 + 4 * 6 + 1);
    assert!(matches!(
        plan.as_slice()[0],
        BarStep::MaskedWrite {
            addr: NV_PMC_ENABLE,
            mask: 0xffff_ffff,
            value: 0xffff_ffff,
        }
    ));

    let ampere = ampere_engines();
    let mut aplan = BarInitPlan::empty();
    plan_cold_boot(ArchFamily::Ampere, &ampere, &mut aplan).unwrap();
    assert_eq!(aplan.len, 2 + 5 * 6 + 1);
    assert!(matches!(
        aplan.as_slice()[0],
        BarStep::MaskedWrite {
            addr: NV_PMC_DEVICE_ENABLE,
            ..
        }
    ));
    // Turing must fail closed on an engine without a verified legacy mask.
    let bad = [EngineResetRequest::new(EngineId::Gsp, 0x1).unwrap()];
    assert_eq!(
        plan_cold_boot(ArchFamily::Turing, &bad, &mut plan),
        Err(BarError::UnknownEngine)
    );
}

#[test]
fn tdr_and_resume_plan_shapes() {
    let ampere = ampere_engines();
    let mut tdr = BarInitPlan::empty();
    plan_tdr_reset(ArchFamily::Ampere, &ampere, &mut tdr).unwrap();
    // No enable-all rewrite: 5 engines x 6 steps + verify.
    assert_eq!(tdr.len, 5 * 6 + 1);
    assert!(!tdr.as_slice().iter().any(|s| matches!(
        s,
        BarStep::MaskedWrite {
            mask: 0xffff_ffff,
            ..
        }
    )));
    // Empty TDR target list is rejected.
    assert_eq!(
        plan_tdr_reset(ArchFamily::Ampere, &[], &mut tdr),
        Err(BarError::InvalidArgument)
    );

    let mut resume = BarInitPlan::empty();
    plan_d3_resume(ArchFamily::Ampere, &ampere, &mut resume).unwrap();
    // Re-enable only: 5 engines x 3 steps + verify, no resets.
    assert_eq!(resume.len, 5 * 3 + 1);
    assert!(!resume
        .as_slice()
        .iter()
        .any(|s| matches!(s, BarStep::ResetEngine { .. })));
}

#[test]
fn timer_stable_decode_and_rollover() {
    // First triple unstable (low word rolled into the high half), second stable.
    let samples = [
        TimerSample::new(0x10, 0xffff_ffff, 0x11),
        TimerSample::new(0x11, 0x0000_0003, 0x11),
    ];
    assert_eq!(read_timer_from_samples(&samples).unwrap(), 0x11_0000_0003);
    // All unstable -> fail closed.
    let bad = [TimerSample::new(1, 2, 3); MAX_TIMER_RETRIES + 4];
    assert_eq!(
        read_timer_from_samples(&bad),
        Err(BarError::UnstableTimerRead)
    );
    assert_eq!(read_timer_from_samples(&[]), Err(BarError::InvalidArgument));
    // Wrap-safe delta: end < start wraps forward by 2^64.
    assert_eq!(timer_elapsed_ticks(u64::MAX, 9), 10);
    assert_eq!(timer_elapsed_ticks(100, 150), 50);
    // 1 MHz ticks: 1500 ticks = 1.5 ms.
    assert_eq!(timer_elapsed_ns(0, 1500, 1_000_000).unwrap(), 1_500_000);
    assert_eq!(timer_elapsed_ns(0, 1, 0), Err(BarError::InvalidArgument));
    assert_eq!(
        timer_elapsed_ns(0, u64::MAX, 1),
        Err(BarError::ArithmeticOverflow)
    );
}

#[test]
fn boot_gate_routing_and_faults() {
    // Pre-GSP families route direct regardless of WPR state.
    for family in [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
    ] {
        let d =
            select_boot_firmware_path(family, WprState::Absent, LifecycleState::Starting).unwrap();
        assert_eq!(d.path, BootPath::PreGspDirect);
        assert_eq!(d.reason, BootReason::ColdBoot);
        assert!(!d.uses_gsp_rm());
    }
    // Turing is legacy-PMC but not is_pre_gsp: needs verified WPR.
    assert_eq!(
        select_boot_firmware_path(
            ArchFamily::Turing,
            WprState::Staged,
            LifecycleState::Starting
        ),
        Err(BarError::WprNotReady)
    );
    let d = select_boot_firmware_path(
        ArchFamily::Turing,
        WprState::Verified,
        LifecycleState::Starting,
    )
    .unwrap();
    assert_eq!(d.path, BootPath::GspRm);
    assert!(d.uses_gsp_rm());
    // Ampere without verified WPR fails closed.
    assert_eq!(
        select_boot_firmware_path(
            ArchFamily::Ampere,
            WprState::Absent,
            LifecycleState::Starting
        ),
        Err(BarError::WprNotReady)
    );
    // Lifecycle states without a firmware decision fail closed.
    assert_eq!(
        select_boot_firmware_path(
            ArchFamily::Ampere,
            WprState::Verified,
            LifecycleState::RunningD0
        ),
        Err(BarError::BadLifecycleState)
    );
    // Resume and TDR reasons propagate.
    let d = select_boot_firmware_path(
        ArchFamily::Ampere,
        WprState::Verified,
        LifecycleState::ResumingD0,
    )
    .unwrap();
    assert_eq!(d.reason, BootReason::D3Resume);
    let d = select_boot_firmware_path(
        ArchFamily::Maxwell2,
        WprState::Absent,
        LifecycleState::TdrResetting,
    )
    .unwrap();
    assert_eq!(
        (d.path, d.reason),
        (BootPath::PreGspDirect, BootReason::TdrReset)
    );
}

#[test]
fn boot_lifecycle_seam_appends_correct_prefix() {
    let cold_gsp = BootDecision::new(BootPath::GspRm, BootReason::ColdBoot);
    let mut plan = LifecyclePlan::empty();
    append_boot_lifecycle_steps(cold_gsp, &mut plan).unwrap();
    assert_eq!(plan.len, 8);
    assert!(plan.steps.contains(&Some(LifecycleStep::BootGspRm)));

    let cold_pre = BootDecision::new(BootPath::PreGspDirect, BootReason::ColdBoot);
    let mut plan2 = LifecyclePlan::empty();
    append_boot_lifecycle_steps(cold_pre, &mut plan2).unwrap();
    assert_eq!(plan2.len, 7);
    assert!(!plan2.steps.contains(&Some(LifecycleStep::BootGspRm)));
    assert!(plan2.steps.contains(&Some(LifecycleStep::InitChannels)));

    let resume = BootDecision::new(BootPath::GspRm, BootReason::D3Resume);
    let mut plan3 = LifecyclePlan::empty();
    append_boot_lifecycle_steps(resume, &mut plan3).unwrap();
    assert_eq!(plan3.len, 4);
    assert!(plan3.steps.contains(&Some(LifecycleStep::PowerUpToD0)));
}

#[test]
fn encoding_is_deterministic_and_bounded() {
    let mut a = BarInitPlan::empty();
    let mut b = BarInitPlan::empty();
    let engines = ampere_engines();
    plan_cold_boot(ArchFamily::Ampere, &engines, &mut a).unwrap();
    plan_cold_boot(ArchFamily::Ampere, &engines, &mut b).unwrap();
    let mut ba = [0u8; 1024];
    let mut bb = [0u8; 1024];
    let na = encode_bar_plan(&a, &mut ba).unwrap();
    let nb = encode_bar_plan(&b, &mut bb).unwrap();
    assert_eq!(na, nb);
    assert_eq!(na % 16, 0);
    assert_eq!(&ba[..na], &bb[..nb]);
    assert_eq!(na, a.len * 16);
    let mut tiny = [0u8; 15];
    assert_eq!(
        encode_bar_plan(&a, &mut tiny),
        Err(BarError::BufferTooSmall)
    );
}
