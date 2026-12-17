//! Host tests for `tearing_model` (`[A]` public DXGI semantics, `[V]`
//! host-only, no VM/GPU/HW). Pins the truth table, reject precedence,
//! and the `caps_allow_tearing=false` fail-closed verdict.

use super::*;

fn valid_tearing() -> TearingInputs {
    TearingInputs {
        swap_effect_is_flip: true,
        sync_interval: 0,
        present_flags: DXGI_PRESENT_ALLOW_TEARING,
        swapchain_flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING,
        windowed_not_exclusive: true,
        caps_allow_tearing: true,
    }
}

#[test]
fn public_constants_match_dxgi_headers() {
    assert_eq!(DXGI_PRESENT_ALLOW_TEARING, 512);
    assert_eq!(DXGI_PRESENT_ALLOW_TEARING, 0x200);
    assert_eq!(DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, 2048);
    assert_eq!(DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, 0x800);
}

#[test]
fn allowed_when_all_tearing_conditions_hold() {
    assert_eq!(
        tearing_eligibility(&valid_tearing()),
        TearingVerdict::Allowed
    );
}

#[test]
fn each_reject_is_isolated() {
    let mut i = valid_tearing();
    i.swap_effect_is_flip = false;
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::NotFlipEffect)
    );

    let mut i = valid_tearing();
    i.sync_interval = 1;
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::SyncIntervalNotZero)
    );

    let mut i = valid_tearing();
    i.swapchain_flags = 0;
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::TearingFlagNotSetOnSwapchain)
    );

    let mut i = valid_tearing();
    i.windowed_not_exclusive = false;
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::ExclusiveFullscreen)
    );

    let mut i = valid_tearing();
    i.caps_allow_tearing = false;
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::CapsDoNotAllowTearing)
    );
}

#[test]
fn reject_precedence_is_first_match_wins() {
    // Every remaining condition also rejects, but the first rule wins.
    let i = TearingInputs {
        swap_effect_is_flip: false,
        sync_interval: 2,
        present_flags: DXGI_PRESENT_ALLOW_TEARING,
        swapchain_flags: 0,
        windowed_not_exclusive: false,
        caps_allow_tearing: false,
    };
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::NotFlipEffect)
    );

    let i = TearingInputs {
        swap_effect_is_flip: true,
        sync_interval: 2,
        present_flags: DXGI_PRESENT_ALLOW_TEARING,
        swapchain_flags: 0,
        windowed_not_exclusive: false,
        caps_allow_tearing: false,
    };
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::SyncIntervalNotZero)
    );

    let i = TearingInputs {
        swap_effect_is_flip: true,
        sync_interval: 0,
        present_flags: DXGI_PRESENT_ALLOW_TEARING,
        swapchain_flags: 0,
        windowed_not_exclusive: false,
        caps_allow_tearing: false,
    };
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::TearingFlagNotSetOnSwapchain)
    );

    let i = TearingInputs {
        swap_effect_is_flip: true,
        sync_interval: 0,
        present_flags: DXGI_PRESENT_ALLOW_TEARING,
        swapchain_flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING,
        windowed_not_exclusive: false,
        caps_allow_tearing: false,
    };
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::ExclusiveFullscreen)
    );
}

#[test]
fn no_tearing_flag_is_valid_vsync_locked_present() {
    let i = TearingInputs {
        swap_effect_is_flip: true,
        sync_interval: 0,
        present_flags: 0,
        swapchain_flags: 0,
        windowed_not_exclusive: false,
        caps_allow_tearing: false,
    };
    assert_eq!(tearing_eligibility(&i), TearingVerdict::Allowed);
}

#[test]
fn pre_oq_p4_allocator_pin_rejects_otherwise_valid_tearing() {
    // Production caps_allow_tearing is literally false until OQ-P4 closes.
    let i = TearingInputs {
        caps_allow_tearing: false,
        ..valid_tearing()
    };
    assert_eq!(
        tearing_eligibility(&i),
        TearingVerdict::InvalidCall(TearingReject::CapsDoNotAllowTearing)
    );
}
