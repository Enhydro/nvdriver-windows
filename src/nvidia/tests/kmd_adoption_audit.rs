//! G5-7 audit of the KMD gate-6 adoption stack (tip 45eccc7).
//!
//! These are source-level counterexamples for the two teardown/restart
//! findings. They are `#[ignore]`d so the normal suite stays green and
//! fail when run with `-- --ignored` on the audited tip.

#[path = "support/source_pins.rs"]
mod source_pins;

/// K1: `DxgkDdiRemoveDevice` does not drain the `vblank_chain` before
/// joining the completion poller. Stop and Surprise have the drain;
/// Remove (including remove-without-stop) does not.
#[test]
#[ignore = "K1: RemoveDevice must drain vblank_chain before the poller join/free"]
fn remove_device_must_drain_vblank_chain_before_poller_join() {
    let src = source_pins::source("kernel-wddm/src/dxgk.rs");
    let start = src
        .find("fn dxgk_ddi_remove_device")
        .expect("remove-device handler");
    let rest = &src[start..];
    let end = rest.find("\n}").unwrap_or(rest.len());
    let body = &rest[..end];
    assert!(
        body.contains("stop_vblank") || body.contains("vblank_chain::"),
        "dxgk_ddi_remove_device must drain vblank_chain before stop_hw_completion_poller"
    );
}

/// K2: `DxgkDdiRestartFromTimeout` installs a fresh `VblankChainState`
/// when `restart_after_tdr` refuses. The hardening checklist says the
/// restart seat is `restart_after_tdr` only; a fresh chain resets token
/// ids/fence/counters and can reopen a chain that Stop made terminal.
#[test]
#[ignore = "K2: RestartFromTimeout must not replace the chain on wrong state"]
fn restart_from_timeout_must_not_replace_the_chain() {
    let src = source_pins::source("kernel-wddm/src/dxgk.rs");
    let start = src
        .find("fn dxgk_ddi_restart_from_timeout")
        .expect("restart handler");
    let rest = &src[start..];
    let end = rest.find("\n}").unwrap_or(rest.len());
    let body = &rest[..end];
    assert!(
        !body.contains("VblankChainState::new"),
        "restart must use restart_after_tdr only; a fresh chain resets the fence"
    );
}

/// C5 (`docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §7-C5): while the gamma
/// caps query/union claim no types, `DxgkDdiSetTargetGamma` must refuse
/// every target/type/count with STATUS_NOT_SUPPORTED instead of
/// returning SUCCESS without programming anything.
#[test]
fn set_target_gamma_refuses_while_gamma_caps_claim_none() {
    let src = source_pins::source("kernel-wddm/src/dxgk.rs");
    let start = src
        .find("fn dxgk_ddi_set_target_gamma(")
        .expect("set-target-gamma handler");
    let doc_start = src[..start]
        .rfind("/// `DxgkDdiSetTargetGamma`")
        .unwrap_or(start);
    let rest = &src[doc_start..];
    let end = rest.find("\n}").expect("handler end");
    let handler = &rest[..end];
    assert!(handler.contains("IRQL: PASSIVE_LEVEL"), "IRQL doc missing");
    assert!(handler.contains("NtStatus::NOT_SUPPORTED.raw()"));
    assert!(!handler.contains("NtStatus::SUCCESS"));

    let mut caps = [0xffu8; 0x250];
    nv_win_core::rmapi::fill_driver_caps_baseline(&mut caps).unwrap();
    let at32 = |off: usize| u32::from_le_bytes(caps[off..off + 4].try_into().unwrap());
    assert_eq!(
        at32(0x30),
        0,
        "GammaRampCaps/ColorTransformCaps union must claim none"
    );
}

/// R2a (`docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` §7-R2):
/// BuildPagingBuffer counting must use the full documented operation
/// index, saturate its counters, and drop the old `& 15` aliasing.
#[test]
fn build_paging_buffer_counting_uses_full_index_saturating() {
    let src = source_pins::source("kernel-wddm/src/dxgk.rs");
    let counters = source_pins::source("kernel-wddm/src/dxgk/paging_counters.rs");
    let start = src
        .find("fn dxgk_ddi_build_paging_buffer(")
        .expect("build-paging-buffer handler");
    let doc_start = src[..start]
        .rfind("/// `DxgkDdiBuildPagingBuffer`")
        .unwrap_or(start);
    let rest = &src[doc_start..];
    let end = rest.find("\n}").expect("handler end");
    let handler = &rest[..end];
    assert!(handler.contains("IRQL: PASSIVE_LEVEL"), "IRQL doc missing");
    assert!(handler.contains("paging_counters::count_operation(arg.operation)"));
    assert!(handler.contains("NtStatus::SUCCESS.raw()"));
    assert!(!src.contains("PAGING_OPS[(arg.operation as usize) & 15]"));
    assert!(counters.contains("paging_op_counter_slot(operation)"));
    assert!(counters.contains("try_update(Ordering::Relaxed, Ordering::Relaxed"));
    assert!(counters.contains("saturating_op_count_inc("));
    assert!(!counters.contains("fetch_update"));
}
