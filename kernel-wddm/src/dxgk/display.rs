//! Display path DDIs: palette, pointer, timings, target gamma/content/colorimetry,
//! detect, connection-change, and monitor-link-info.

use crate::dxgk::{display_hooks, record_if_changed, WddmAdapterContext};
use crate::klog;
use crate::nt::{NtStatusRaw, Pvoid};
use core::sync::atomic::AtomicU64;
use nv_win_abi::NtStatus;

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_palette(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // Layout now pinned [D] (see nv_win_abi::wddm_args::DxgkArgSetPalette):
    // real args are bounds-checked and logged change-only; nothing is
    // programmed (no palettized scanout path exists). Palette entries
    // are arbitrary colors, so the monotonic gamma-ramp validator in
    // color_cursor_model does not apply here and is not called.
    if args.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgSetPalette>())
    };
    let end_ok = parsed
        .first_entry
        .checked_add(parsed.num_entries)
        .is_some_and(|end| end <= 256);
    let table_ok = parsed.num_entries == 0 || parsed.lookup_table != 0;
    let code: u64 = if end_ok && table_ok {
        1
    } else if !end_ok {
        2
    } else {
        3
    };
    static PALETTE_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.vid_pn_source_id)
        | ((parsed.first_entry as u64) << 32)
        | ((parsed.num_entries as u64) << 40)
        | (code << 56);
    record_if_changed(
        &PALETTE_LAST,
        b"KdPalette",
        key,
        u64::from(parsed.vid_pn_source_id),
        u64::from(parsed.first_entry),
        u64::from(parsed.num_entries),
        code,
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_pointer_position(
    adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // Layout pinned [D] (nv_win_abi::wddm_args::DxgkArgSetPointerPosition):
    // real X/Y/source/flags are classified by
    // color_cursor_model::clip_cursor against the head-0 mode and
    // logged change-only. Nothing is programmed (no scanout cursor
    // path). Clip size uses the 64px model size as the classification
    // assumption (the position args carry no size).
    if args.is_null() || adapter.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgSetPointerPosition>())
    };
    // SAFETY: adapter is this adapter's WddmAdapterContext pointer from the dxgkrnl DDI call (null-checked at handler entry)
    let ctx = unsafe { &*adapter.cast::<WddmAdapterContext>() };
    let mode = ctx.display.heads.first().map(|head| head.mode).unwrap_or(
        nv_win_core::gpu::display::DisplayMode {
            width: 1280,
            height: 800,
            refresh_hz: 60,
            bits_per_pixel: 32,
        },
    );
    let timing = nv_win_core::gpu::display::mpo_model::DisplayTiming {
        width: mode.width,
        height: mode.height,
        refresh_millihz: mode.refresh_hz.saturating_mul(1000),
        pixel_clock_khz: 0,
    };
    let (visibility, _clip) =
        nv_win_core::gpu::display::color_cursor_model::clip_cursor(&timing, 64, parsed.x, parsed.y);
    let vis_code = visibility as u64;
    static PTRPOS_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    // Change-only key deliberately EXCLUDES x/y: the pointer moves on every
    // mouse event and would otherwise flood the bounded klog ring. The
    // logged x/y are those of the first call after a visibility/flags/
    // source change.
    let key = u64::from(parsed.vid_pn_source_id) | ((parsed.flags as u64) << 8) | (vis_code << 40);
    record_if_changed(
        &PTRPOS_LAST,
        b"KdPtrPos",
        key,
        vis_code,
        parsed.x as i64 as u64,
        parsed.y as i64 as u64,
        u64::from(parsed.vid_pn_source_id),
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_pointer_shape(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // Layout pinned [D] (nv_win_abi::wddm_args::DxgkArgSetPointerShape):
    // real size/hotspot/format flags are validated by
    // color_cursor_model::validate_pointer (surface = pPixels as the
    // opaque nonzero id) and logged change-only. Nothing is programmed.
    if args.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgSetPointerShape>())
    };
    let format = if parsed.flags & nv_win_abi::wddm_args::POINTER_FLAG_MONOCHROME != 0 {
        nv_win_core::gpu::display::color_cursor_model::CursorFormat::XorMask
    } else if parsed.flags & nv_win_abi::wddm_args::POINTER_FLAG_MASKED_COLOR != 0 {
        nv_win_core::gpu::display::color_cursor_model::CursorFormat::PremulArgb8888
    } else {
        nv_win_core::gpu::display::color_cursor_model::CursorFormat::Argb8888
    };
    let width_u16 = match (u16::try_from(parsed.width), u16::try_from(parsed.x_hot)) {
        (Ok(w), Ok(_x))
            if u16::try_from(parsed.height).is_ok() && u16::try_from(parsed.y_hot).is_ok() =>
        {
            Some(w)
        }
        _ => None,
    };
    let code: u64 = match width_u16 {
        None => 1, // BadSize (width/height/hotspot beyond u16 range)
        Some(width) => {
            let decision = nv_win_core::gpu::display::color_cursor_model::validate_pointer(
                width,
                format,
                parsed.x_hot as u16,
                parsed.y_hot as u16,
                parsed.pixels,
            );
            match decision {
                Ok(_) => 0,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::BadSize) => 1,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::BadHotspot) => 2,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::NoSurface) => 3,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::NotVisible) => 4,
                // BadPitch is unreachable from validate_pointer (pitch is
                // validated separately via validate_cursor_pitch); map it
                // to its own code so the match stays exhaustive.
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::BadPitch) => 5,
            }
        }
    };
    static PTRSHAPE_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.vid_pn_source_id)
        | ((parsed.flags as u64) << 8)
        | ((parsed.width as u64) << 16)
        | ((parsed.height as u64) << 40);
    record_if_changed(
        &PTRSHAPE_LAST,
        b"KdPtrShp",
        key ^ (code << 56),
        code,
        u64::from(parsed.width),
        u64::from(parsed.height),
        u64::from(parsed.vid_pn_source_id),
    );
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetTimingsFromVidPn` (PASSIVE_LEVEL). `DXGKARG_SETTIMINGSFROMVIDPN`: hFunctionalVidPn +0x00, SetFlags
/// +0x08, pResultsFlags +0x10, PathCount +0x18, pSetTimingPathInfo +0x20 (array of 0x38-byte
/// `DXGK_SET_TIMING_PATH_INFO`). `[A]` dxgkrnl's `VIDPN_MGR::CheckDdiSetTimingsViolationOnPathInfo` (kd disasm)
/// requires, per path on output: the first 0x10 bytes unchanged, OutputFlags (+0x10) < 2, the glitch byte (+0x33)
/// zero, `TargetState` (+0x18, `DXGK_CONNECTION_CHANGE`) with a non-zero `ConnectionChangeId` and a
/// `ConnectionStatus` (bits 24..27 of the dword at +0x20) of 0xC/0xD/0xE (0xE = link configuration succeeded;
/// mandatory when the input `VidPnPathUpdates` == 3). A zeroed TargetState made dxgkrnl flag a driver violation
/// (0xC0000183 per source) and drop the path. No scanout programming yet: the existing firmware/1280x800 path stays.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_timings_from_vid_pn(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    static CHANGE_ID: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0x100);
    static TARGET_CHANGE_ID: [core::sync::atomic::AtomicU64; 16] =
        [const { core::sync::atomic::AtomicU64::new(0) }; 16];
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let a = args.cast::<u8>();
    // SAFETY: fixed-offset pointer field read unaligned from the dxgkrnl-owned argument block (null-checked at handler entry)
    let results = unsafe { a.add(0x10).cast::<*mut u32>().read_unaligned() };
    // SAFETY: args was null-checked at entry; fixed-offset count/list fields of the dxgkrnl-owned argument struct are read unaligned
    let count = unsafe { a.add(0x18).cast::<u32>().read_unaligned() };
    // SAFETY: args was null-checked at entry; fixed-offset count/list fields of the dxgkrnl-owned argument struct are read unaligned
    let infos = unsafe { a.add(0x20).cast::<*mut u8>().read_unaligned() };
    if !results.is_null() {
        // SAFETY: results pointer was null-checked immediately above
        unsafe { results.write_unaligned(0) };
    }
    let mut first_target = 0u32;
    if !infos.is_null() && count <= 16 {
        for i in 0..count as usize {
            // SAFETY: count <= 16 and infos non-null were checked immediately above; entry stride 0x38 stays within the dxgkrnl-owned infos array
            let p = unsafe { infos.add(i * 0x38) };
            // SAFETY: infos entry target dword: count <= 16 and infos non-null were checked immediately above; entries are 0x38-byte records
            let target = unsafe { p.cast::<u32>().read_unaligned() };
            if i == 0 {
                first_target = target;
            }
            // Stable per-target ConnectionChangeId: dxgkrnl treats a new id as a new connector change, so an
            // unchanged target must repeat its previously reported id (docs: DXGK_SET_TIMING_PATH_INFO.TargetState).
            let slot = &TARGET_CHANGE_ID[(target as usize) & 15];
            let mut id = slot.load(core::sync::atomic::Ordering::Relaxed);
            if id == 0 {
                id = CHANGE_ID.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                slot.store(id, core::sync::atomic::Ordering::Relaxed);
            }
            // SAFETY: args null-checked at entry; p is entry i (< count <= 16 checked above) of dxgkrnl's 0x38-byte path-info array, and every write stays within that entry's documented offsets
            unsafe {
                p.add(0x10).cast::<u32>().write_unaligned(0); // OutputFlags
                p.add(0x18).cast::<u64>().write_unaligned(id); // TargetState.ConnectionChangeId
                p.add(0x20)
                    .cast::<u32>()
                    .write_unaligned((target & 0x00ff_ffff) | (0xE << 24)); // LinkConfigurationSucceeded
                p.add(0x24).cast::<u32>().write_unaligned(10); // LinkTargetType (DisplayPort external)
                p.add(0x28).cast::<u32>().write_unaligned(0); // MonitorConnectFlags
                p.add(0x2c).cast::<u32>().write_unaligned(0);
                p.add(0x30).cast::<u32>().write_unaligned(0); // glitch info
            }
        }
    }
    klog::record(b"SetTimng", u64::from(count), u64::from(first_target), 0, 0);
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetTargetGamma`. IRQL: PASSIVE_LEVEL [D] (always PASSIVE;
/// supporting code should be pageable [D]).
///
/// Honesty refusal (display WI-0 / OQ-4 + C5): the zero caps baseline claims
/// no gamma programming pre-gate-5 (`GammaRampCaps`/`ColorTransformCaps` and
/// `DXGK_TARGET_GAMMA_CAPS` claim no gamma types [D]), so every well-formed
/// call returns `STATUS_NOT_SUPPORTED` for every target/ramp type/count
/// without programming a LUT, instead of a bare `SUCCESS` no-op.
/// The `DxgkDdiSetTargetGamma` argument contract requires both the miniport
/// context and the request block; a null pointer is `STATUS_INVALID_PARAMETER`.
/// OQ-4 ruled deny-by-default.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_target_gamma(
    adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if adapter.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // OQ-4 (recorded, not solved here): the exact documented return domain for
    // SetTargetGamma type values is re-pinned against the WDK header on a
    // Windows host by WI-8P; the fail-closed refusal below stands until then.
    klog::record(b"KdNoGam", 0, 0, 0, 0);
    NtStatus::NOT_SUPPORTED.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_target_content_type(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_target_analog_copy_protection(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetTargetAdjustedColorimetry`. IRQL: PASSIVE_LEVEL [D].
///
/// Honesty refusal (display WI-0 / OQ-4): caps claim no HDR/colorimetry
/// programming pre-gate-5, so a well-formed call returns
/// `STATUS_NOT_SUPPORTED` (never a bare `SUCCESS` no-op). A null miniport
/// context or colorimetry request pointer is `STATUS_INVALID_PARAMETER`.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_target_adjusted_colorimetry(
    adapter: Pvoid,
    target_id: u32,
    adjusted_colorimetry: Pvoid,
) -> NtStatusRaw {
    if adapter.is_null() || adjusted_colorimetry.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // OQ-4: return-domain re-pin is deferred to the WI-3P Program slice; the
    // fail-closed refusal below stands until then (also keep `target_id`
    // observable on the counter).
    klog::record(b"KdNoCol", u64::from(target_id), 0, 0, 0);
    NtStatus::NOT_SUPPORTED.raw()
}

/// `DxgkDdiDisplayDetectControl`. IRQL: PASSIVE_LEVEL [D].
/// Poll/EnableHpd/DisableHpd verdicts follow `child_model::display_detect_verdict`
/// (polls accepted for AlwaysConnected — liverun1 CM_PROB_FAILED_POST_START
/// correction); only undefined Type values refuse. WI-7 adds: on an accepted
/// poll for the AlwaysConnected child, feed a PASSIVE `observe(LevelHigh)` tick
/// into the display_state FSM (a proven no-op for AlwaysConnected, not a
/// hardware/timer claim); Interruptible polled level has no pre-G5 source so
/// no transition is guessed.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_display_detect_control(
    adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if adapter.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGKARG_DISPLAYDETECTCONTROL is one
    // documented bitfield word at +0 [D]; unaligned read is safe.
    let word = unsafe { core::ptr::read_unaligned(args.cast::<u32>()) };
    let awareness = if nv_win_core::gpu::display::vidpn_model::child_policy_always_connected() {
        nv_win_core::gpu::display::child_model::HpdAwareness::AlwaysConnected
    } else {
        nv_win_core::gpu::display::child_model::HpdAwareness::Interruptible
    };
    let verdict = nv_win_core::gpu::display::child_model::display_detect_verdict(word, awareness);
    let refused =
        verdict == nv_win_core::gpu::display::child_model::DisplayDetectVerdict::InvalidParameter;
    let ty = (word >> 24) & 0xf;
    let is_poll = ty == nv_win_core::gpu::display::child_model::DISPLAYDETECTCONTROL_POLLONE
        || ty == nv_win_core::gpu::display::child_model::DISPLAYDETECTCONTROL_POLLALL;
    if is_poll || refused {
        // Logged AFTER the verdict (F7): field c = accepted (1) or
        // refused (0), so the record distinguishes arrival from outcome.
        static DETCTL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &DETCTL_LAST,
            b"KdDetCtl",
            u64::from(word),
            u64::from(word & 0x00ff_ffff),
            u64::from(ty),
            u64::from(!refused),
            0,
        );
    }
    if refused {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    if is_poll && awareness == nv_win_core::gpu::display::child_model::HpdAwareness::AlwaysConnected
    {
        // SAFETY: adapter was null-checked at entry; it is the live context
        // and this DDI is the sole writer of the per-adapter FSM state.
        let ctx = unsafe { &mut *adapter.cast::<WddmAdapterContext>() };
        // PASSIVE AlwaysConnected observe tick (no-op; errors bump KdHpdFs).
        display_hooks::observe_always_connected_poll(ctx);
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_query_connection_change(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // `[A]` WDK ntstatus.h (10.0.26100.0): STATUS_ALREADY_COMPLETE = 0x000000FF. No connection change is queued, so
    // report "nothing pending" and leave the output untouched instead of returning a zeroed (valid-looking) change.
    // IRQL: PASSIVE_LEVEL.
    const STATUS_ALREADY_COMPLETE: NtStatusRaw = 0x0000_00FF;
    klog::record(b"QryConnC", args as usize as u64, 0, 0, 0);
    STATUS_ALREADY_COMPLETE
}

/// `DxgkDdiUpdateMonitorLinkInfo` (PASSIVE_LEVEL). dxgkrnl passes a small input-only argument (first dword = the
/// child/target uid, 0x100 observed). The link carries no negotiated DP training state we need to publish yet, so
/// report success; returning NOT_SUPPORTED makes dxgkrnl abort monitor creation.
/// `DxgkDdiUpdateMonitorLinkInfo`. IRQL: PASSIVE_LEVEL [D]
/// ("always called at PASSIVE level"). Writes the documented
/// output words honestly: Capabilities = 0 (no link-tied extra
/// capabilities claimed — stereo/HDR/VRR etc. are not wired) and
/// DitheringSupport = 0 (no wire-format dithering preference
/// claimed). UsageHints is input and preserved. A null info
/// pointer is a parameter error [D].
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_update_monitor_link_info(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGKARG_UPDATEMONITORLINKINFO is the
    // pinned 16-byte mirror; read_unaligned is alignment-safe.
    let parsed = unsafe {
        core::ptr::read_unaligned(
            args.cast::<nv_win_abi::wddm_args::DxgkArgUpdateMonitorLinkInfo>(),
        )
    };
    if parsed.monitor_link_info == 0 {
        static MONLI_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let key = u64::from(parsed.video_present_target_id) | (1 << 40);
        record_if_changed(
            &MONLI_LAST,
            b"KdMonLI",
            key,
            u64::from(parsed.video_present_target_id),
            0,
            0,
            0,
        );
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let info = parsed.monitor_link_info as *mut u8;
    // SAFETY: info pointer non-null checked above; DXGK_MONITORLINKINFO
    // is the pinned 12-byte mirror (UsageHints in @+0 preserved,
    // Capabilities+DitheringSupport out @+4..+12 zeroed).
    let hints = unsafe { core::ptr::read_unaligned(info.cast::<u32>()) };
    // SAFETY: same non-null pinned info block as the read above;
    // the 8-byte write covers exactly Capabilities..DitheringSupport.
    unsafe { core::ptr::write_unaligned(info.add(4).cast::<u64>(), 0) };
    static MONLI_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.video_present_target_id) | ((hints as u64) << 32);
    record_if_changed(
        &MONLI_LAST,
        b"KdMonLI",
        key,
        u64::from(parsed.video_present_target_id),
        u64::from(hints),
        0,
        0,
    );
    NtStatus::SUCCESS.raw()
}
