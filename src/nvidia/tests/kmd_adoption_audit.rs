//! G5-7 audit of the KMD gate-6 adoption stack (tip 45eccc7).
//!
//! These are source-level counterexamples for the two teardown/restart
//! findings. They are `#[ignore]`d so the normal suite stays green and
//! fail when run with `-- --ignored` on the audited tip.

/// K1: `DxgkDdiRemoveDevice` does not drain the `vblank_chain` before
/// joining the completion poller. Stop and Surprise have the drain;
/// Remove (including remove-without-stop) does not.
#[test]
#[ignore = "K1: RemoveDevice must drain vblank_chain before the poller join/free"]
fn remove_device_must_drain_vblank_chain_before_poller_join() {
    let src = include_str!("../../../kernel-wddm/src/dxgk.rs");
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
    let src = include_str!("../../../kernel-wddm/src/dxgk.rs");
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
