//! VidPn, scanline, and control-interrupt DDI implementations.

use crate::dxgk::{
    ddi_count, kmdod, record_if_changed, DxgkArgControlInterrupt2, DxgkArgControlInterrupt3,
    DxgkArgGetScanLine, DxgkArgIsSupportedVidPn, DxgkArgSetVidPnSourceVisibility,
    WddmAdapterContext,
};
use crate::klog;
use crate::nt::{KeQueryUnbiasedInterruptTime, NtStatusRaw, Pvoid};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use nv_win_abi::NtStatus;

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_recommend_functional_vid_pn(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    klog::record(b"RecVidPn", 0, 0, 0, 0);
    // SAFETY: per the kmdod vidpn contract; miniport context and args are the dxgkrnl DDI arguments validated at handler entry
    unsafe { kmdod::vidpn::recommend_functional_vidpn(miniport_device_context, args) }
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_is_supported_vid_pn(
    miniport_device_context: Pvoid,
    args: *mut DxgkArgIsSupportedVidPn,
) -> NtStatusRaw {
    // Fix (1/5) per VIDPN_STUB_FIXES, wired through `vidpn_model`:
    // null desired VidPn and empty topology are supported; the single
    // 0 -> 0x100 path is supported; anything else is InvalidTopology
    // (0xC01E0300, documented in VIDPN_STUB_FIXES.md). The display-only
    // entry point (`kmdod::vidpn::is_supported_vidpn`) is unchanged.
    const INVALID_TOPOLOGY: NtStatusRaw = 0xC01E_0300_u32 as NtStatusRaw;
    klog::record(b"IsSupVPn", 0, 0, 0, 0);
    if args.is_null() || miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args };
    let h_vid_pn = arg.h_desired_vid_pn;
    arg.is_vid_pn_supported = u8::from(h_vid_pn.is_null());
    if h_vid_pn.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let vp_if = match unsafe { kmdod::vidpn::vidpn_interface(ctx, h_vid_pn) } {
        Ok(iface) => iface,
        Err(st) => return st,
    };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let get_topology: kmdod::vidpn::GetTopologyFn = unsafe { kmdod::vidpn::slot(vp_if, 1) };
    let mut topology: Pvoid = core::ptr::null_mut();
    let mut iface: Pvoid = core::ptr::null_mut();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    let st = unsafe { get_topology(h_vid_pn, &mut topology, &mut iface) };
    if st < 0 {
        return st;
    }
    if topology.is_null() || iface.is_null() {
        return INVALID_TOPOLOGY;
    }
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let first: kmdod::vidpn::FirstPathFn = unsafe { kmdod::vidpn::slot(iface, 5) };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let next: kmdod::vidpn::NextPathFn = unsafe { kmdod::vidpn::slot(iface, 6) };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let release: kmdod::vidpn::RelPathFn = unsafe { kmdod::vidpn::slot(iface, 8) };
    let mut path: *const u8 = core::ptr::null();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    let st = unsafe { first(topology, &mut path) };
    if st < 0 {
        return st;
    }
    if path.is_null() {
        arg.is_vid_pn_supported = 1;
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: path is a live VidPn path object from the topology iterator above (non-null checked); unaligned u32 read within it
    let src = unsafe { core::ptr::read_unaligned(path.cast::<u32>()) };
    // SAFETY: path is a live VidPn path object from the topology iterator above (non-null checked); unaligned u32 read within it
    let tgt = unsafe { core::ptr::read_unaligned(path.add(4).cast::<u32>()) };
    let mut second: *const u8 = core::ptr::null();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    let st_next = unsafe { next(topology, path, &mut second) };
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    unsafe { release(topology, path) };
    if st_next < 0 {
        return st_next;
    }
    let extra = !second.is_null();
    if extra {
        // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
        unsafe { release(topology, second) };
    }
    let path_count = if extra { 2usize } else { 1usize };
    let verdict =
        nv_win_core::gpu::display::vidpn_model::topology_support(true, path_count, src, tgt);
    let supported = matches!(
        verdict,
        Ok(nv_win_core::gpu::display::vidpn_model::TopologyVerdict::Supported)
    );
    arg.is_vid_pn_supported = u8::from(supported);
    if supported {
        NtStatus::SUCCESS.raw()
    } else {
        klog::record(
            b"KdSupChk",
            u64::from(src),
            u64::from(tgt),
            u64::from(extra),
            INVALID_TOPOLOGY as u32 as u64,
        );
        INVALID_TOPOLOGY
    }
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_recommend_monitor_modes(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    klog::record(b"RecMonM", 0, 0, 0, 0);
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // WI-2 delegated seat: kmdod::vidpn::recommend_monitor_modes snapshots the
    // validated retained EDID (WI-1), offers matrix-feasible base/custom
    // supplemental modes, and preserves the synthetic fallback byte-for-byte
    // when retention has no validated source. Caps-neutral.
    // SAFETY: per the kmdod vidpn contract; miniport context and args are the dxgkrnl DDI arguments validated at handler entry
    unsafe { kmdod::vidpn::recommend_monitor_modes(miniport_device_context, args) }
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_enum_vid_pn_cofunc_modality(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    ddi_count(5);
    klog::record(b"EnumCofn", 0, 0, 0, 0);
    // SAFETY: per the kmdod vidpn contract; miniport context and args are the dxgkrnl DDI arguments validated at handler entry
    unsafe { kmdod::vidpn::enum_vidpn_cofunc_modality(miniport_device_context, args) }
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_vid_pn_source_visibility(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSetVidPnSourceVisibility,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    klog::record(
        b"SetVis",
        u64::from(arg.vid_pn_source_id),
        u64::from(arg.visible),
        0,
        0,
    );
    // Uncapped call counters (SetVis itself is capped in klog): total and visible=TRUE calls, logged every 32nd call.
    static SETVIS_TOTAL: AtomicU32 = AtomicU32::new(0);
    static SETVIS_TRUE: AtomicU32 = AtomicU32::new(0);
    if arg.visible != 0 {
        SETVIS_TRUE.fetch_add(1, Ordering::Relaxed);
    }
    let total = SETVIS_TOTAL.fetch_add(1, Ordering::Relaxed) + 1;
    if total % 32 == 0 {
        klog::record(
            b"SetVisN",
            u64::from(total),
            u64::from(SETVIS_TRUE.load(Ordering::Relaxed)),
            0,
            0,
        );
    }
    // P-GLM-16 one-run loop-diagnosis counters (observability only; no
    // behavior change): cumulative per-(visible, source-bucket) counts
    // plus inter-call gap buckets (ms, KeQueryUnbiasedInterruptTime in
    // 100 ns units), snapshotted every 1024 calls. Buckets: 0 = src0,
    // 1 = src1, 2 = src2-3, 3 = D3DDDI_ID_ALL (0xFFFF_FFFF), 4 = other.
    // SetVisC=(F0,F1,F2,FAll) SetVisD=(FOther,T0,T1,T2)
    // SetVisE=(TAll,TOther,CommitTotal,total) SetVisI=gap buckets.
    static SVF0: AtomicU32 = AtomicU32::new(0);
    static SVF1: AtomicU32 = AtomicU32::new(0);
    static SVF2: AtomicU32 = AtomicU32::new(0);
    static SVF3: AtomicU32 = AtomicU32::new(0);
    static SVF4: AtomicU32 = AtomicU32::new(0);
    static SVT0: AtomicU32 = AtomicU32::new(0);
    static SVT1: AtomicU32 = AtomicU32::new(0);
    static SVT2: AtomicU32 = AtomicU32::new(0);
    static SVT3: AtomicU32 = AtomicU32::new(0);
    static SVT4: AtomicU32 = AtomicU32::new(0);
    static SVGAP_LT1: AtomicU32 = AtomicU32::new(0);
    static SVGAP_1_16: AtomicU32 = AtomicU32::new(0);
    static SVGAP_17_100: AtomicU32 = AtomicU32::new(0);
    static SVGAP_GT100: AtomicU32 = AtomicU32::new(0);
    static SVLAST_TS: AtomicU64 = AtomicU64::new(0);
    let sv_bucket = match arg.vid_pn_source_id {
        0 => 0,
        1 => 1,
        2 | 3 => 2,
        u32::MAX => 3,
        _ => 4,
    };
    let sv_ctr = match (arg.visible != 0, sv_bucket) {
        (false, 0) => &SVF0,
        (false, 1) => &SVF1,
        (false, 2) => &SVF2,
        (false, 3) => &SVF3,
        (false, _) => &SVF4,
        (true, 0) => &SVT0,
        (true, 1) => &SVT1,
        (true, 2) => &SVT2,
        (true, 3) => &SVT3,
        (true, _) => &SVT4,
    };
    sv_ctr.fetch_add(1, Ordering::Relaxed);
    // SAFETY: KeQueryUnbiasedInterruptTime is a plain kernel query
    // (no pointers); this DDI runs at PASSIVE_LEVEL [D].
    let sv_now100 = unsafe { KeQueryUnbiasedInterruptTime() } as u64;
    let sv_prev100 = SVLAST_TS.swap(sv_now100, Ordering::Relaxed);
    if sv_prev100 != 0 {
        let sv_gap_ms = sv_now100.saturating_sub(sv_prev100) / 10_000;
        let sv_gap = if sv_gap_ms < 1 {
            &SVGAP_LT1
        } else if sv_gap_ms <= 16 {
            &SVGAP_1_16
        } else if sv_gap_ms <= 100 {
            &SVGAP_17_100
        } else {
            &SVGAP_GT100
        };
        sv_gap.fetch_add(1, Ordering::Relaxed);
    }
    if total % 1024 == 0 {
        klog::record(
            b"SetVisC",
            u64::from(SVF0.load(Ordering::Relaxed)),
            u64::from(SVF1.load(Ordering::Relaxed)),
            u64::from(SVF2.load(Ordering::Relaxed)),
            u64::from(SVF3.load(Ordering::Relaxed)),
        );
        klog::record(
            b"SetVisD",
            u64::from(SVF4.load(Ordering::Relaxed)),
            u64::from(SVT0.load(Ordering::Relaxed)),
            u64::from(SVT1.load(Ordering::Relaxed)),
            u64::from(SVT2.load(Ordering::Relaxed)),
        );
        klog::record(
            b"SetVisE",
            u64::from(SVT3.load(Ordering::Relaxed)),
            u64::from(SVT4.load(Ordering::Relaxed)),
            u64::from(kmdod::vidpn::COMMIT_TOTAL.load(Ordering::Relaxed)),
            u64::from(total),
        );
        klog::record(
            b"SetVisI",
            u64::from(SVGAP_LT1.load(Ordering::Relaxed)),
            u64::from(SVGAP_1_16.load(Ordering::Relaxed)),
            u64::from(SVGAP_17_100.load(Ordering::Relaxed)),
            u64::from(SVGAP_GT100.load(Ordering::Relaxed)),
        );
    }
    // `[V]`-model mirror (present_gate::note_visibility): the model has no
    // latched scanout address until gate 5 programs one, so a nonzero
    // model code here is the expected gap evidence, not a failure
    // (blink rule: never visible without a programmed address; 0 = accept,
    // 2 = NullAddress, 5 = NotVisible). KMD behavior unchanged.
    let mut vis_all: Option<u64> = None;
    let (st, req, model_ok) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        if arg.vid_pn_source_id == u32::MAX {
            // P-GLM-19/G5-7 F3: D3DDDI_ID_ALL applies to every head,
            // both directions (the TRUE form was INVALID_PARAMETER
            // until now — asymmetric failure surface with no
            // documented basis; the struct page is silent on the
            // sentinel). Recording every head's visibility is
            // metadata truth either way. Direction is logged (KdVisAll
            // d=0 blank / d=1 show) so first-run evidence shows which
            // form dxgkrnl actually sends.
            let show = arg.visible != 0;
            for head in 0..4u32 {
                let _ = ctx.display.set_visibility(head, show);
            }
            // Mirror covers source 0 only (single-source wiring);
            // DisplayEngine heads 0..3 above are the metadata truth.
            let (req, ok) = ctx.present_gate.note_visibility(0, show);
            vis_all = Some(u64::from(show));
            (NtStatus::SUCCESS, req, ok)
        } else {
            let st = NtStatus::from_nv_status(
                ctx.display
                    .set_visibility(arg.vid_pn_source_id, arg.visible != 0),
            );
            let (req, ok) = ctx
                .present_gate
                .note_visibility(arg.vid_pn_source_id, arg.visible != 0);
            (st, req, ok)
        }
    };
    if let Some(dir) = vis_all {
        static VISALL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &VISALL_LAST,
            b"KdVisAll",
            1 | (dir << 8),
            u64::from(total),
            0,
            0,
            dir,
        );
    }
    klog::record(
        b"FlipVis",
        req,
        model_ok,
        u64::from(arg.vid_pn_source_id),
        0,
    );
    st.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_get_scan_line(
    miniport_device_context: Pvoid,
    args: *mut DxgkArgGetScanLine,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args };
    // `[V]`-model scanline (present_gate::scanline): advances only across
    // vblank ticks driven by the 60 Hz vsync timer, so a frozen raster
    // means no vblank arrived. The legacy synthetic counter is still
    // consulted for drift detection (transition-only `ScanDiv` log is the
    // gap evidence gate 5 closes), which also keeps this DDI's
    // display-engine consult intact. Computed under the adapter lock,
    // logged after it (klog takes its own lock). No per-call log:
    // GetScanLine is hot-path frequent.
    let (sl, vb, eq, changed) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let (sl, vb) = crate::vblank_chain::scanline_at_now(&mut ctx.vblank_chain);
        let legacy_eq = match ctx.display.get_scanline(arg.vid_pn_target_id) {
            Ok((l, b)) => l == sl && b == vb,
            Err(_) => false,
        };
        let (eq, changed) = ctx.present_gate.note_scan_compare(legacy_eq);
        (sl, vb, eq, changed)
    };
    if changed {
        klog::record(b"ScanDiv", eq, u64::from(sl), u64::from(vb), 0);
    }
    arg.scan_line = sl;
    arg.in_vertical_blank = u8::from(vb);
    static SCAN_COUNT: AtomicU64 = AtomicU64::new(0);
    let count = SCAN_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if count % 1024 == 0 {
        klog::record(
            b"ScanC",
            count,
            u64::from(arg.vid_pn_target_id),
            u64::from(sl),
            u64::from(vb),
        );
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_control_interrupt2(
    miniport_device_context: Pvoid,
    arg: DxgkArgControlInterrupt2,
) -> NtStatusRaw {
    klog::record(
        b"CtrlInt2",
        arg.interrupt_type as u64,
        arg.interrupt_state as u64,
        0,
        0,
    );
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // `[A]` WDK: DXGK_INTERRUPT_STATE / DXGK_CRTC_VSYNC_STATE both use 0 = ENABLE (1 = disable keep phase,
    // 2 = disable no phase); the old code read nonzero as enable.
    let enable = arg.interrupt_state == 0;
    // Honest type gate (T-g/N8): unsupported types return the
    // documented STATUS_NOT_IMPLEMENTED [D] instead of claiming
    // an enable that never happens. Guard sits before the locked
    // region so KMD-lead arm wiring inside it is untouched.
    if !nv_win_core::wddm_state::WddmState::control_interrupt_supported(arg.interrupt_type) {
        static CIUNS2_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &CIUNS2_LAST,
            b"KdCiUns",
            u64::from(arg.interrupt_type),
            u64::from(arg.interrupt_type),
            u64::from(enable),
            0,
            0,
        );
        return NtStatus::NOT_IMPLEMENTED.raw();
    }
    let st = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.display.control_vsync(0, enable);
        ctx.wddm_state.control_interrupt(arg.interrupt_type, enable)
    };
    // `[V]`-model mirror for the CRTC/full path (source 0).
    let (mapped, en, allowed) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let r = ctx.present_gate.note_control(arg.interrupt_type, enable, 0);
        // Vblank arm seat (G6): EN write only under the gate-6 permit
        // (deny-by-default today: intent recorded, nothing programmed).
        let permit = ctx
            .present_gate
            .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)
            == nv_win_core::hw_gate::GateDecision::Allow;
        let _ = crate::vblank_chain::control_vblank(
            &mut ctx.vblank_chain,
            &mut ctx.bar0_map,
            arg.interrupt_type,
            enable,
            permit,
        );
        r
    };
    if mapped != 0 {
        klog::record(b"VsCtlMd", u64::from(arg.interrupt_type), en, allowed, 0);
    }
    NtStatus::from_nv_status(st).raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_control_interrupt3(
    miniport_device_context: Pvoid,
    args: *const DxgkArgControlInterrupt3,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    klog::record(
        b"CtrlInt3",
        arg.interrupt_type as u64,
        arg.interrupt_state as u64,
        u64::from(arg.vid_pn_source_id),
        0,
    );
    // `[A]` d3dkmddi.h (10.0.26100): DXGK_INTERRUPT_ENABLE = 0, DXGK_INTERRUPT_DISABLE = 1 (was inverted, `!= 0`).
    let enable = arg.interrupt_state == 0;
    // Honest type gate (T-g/N8): same documented
    // STATUS_NOT_IMPLEMENTED refusal as CI2, before the locked
    // region (arm wiring inside stays untouched).
    if !nv_win_core::wddm_state::WddmState::control_interrupt_supported(arg.interrupt_type) {
        static CIUNS3_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &CIUNS3_LAST,
            b"KdCiUns",
            u64::from(arg.interrupt_type) | (1 << 40),
            u64::from(arg.interrupt_type),
            u64::from(enable),
            u64::from(arg.vid_pn_source_id),
            0,
        );
        return NtStatus::NOT_IMPLEMENTED.raw();
    }
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let _ = ctx.display.control_vsync(arg.vid_pn_source_id, enable);
    let st = NtStatus::from_nv_status(ctx.wddm_state.control_interrupt(arg.interrupt_type, enable));
    drop(_guard);
    // `[V]`-model mirror for the per-source path (ControlInterrupt3),
    // consulted after the original locked region; logged outside any
    // adapter lock (klog takes its own lock).
    let (mapped, en, allowed) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard2 = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let r = ctx
            .present_gate
            .note_control(arg.interrupt_type, enable, arg.vid_pn_source_id);
        // Vblank arm seat (G6, per-source): same single predicate as CI2.
        let permit = ctx
            .present_gate
            .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)
            == nv_win_core::hw_gate::GateDecision::Allow;
        let _ = crate::vblank_chain::control_vblank(
            &mut ctx.vblank_chain,
            &mut ctx.bar0_map,
            arg.interrupt_type,
            enable,
            permit,
        );
        r
    };
    if mapped != 0 {
        klog::record(
            b"VsCtlMd",
            u64::from(arg.interrupt_type),
            en,
            allowed,
            u64::from(arg.vid_pn_source_id),
        );
    }
    st.raw()
}

/// `STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY`: documented name
/// and semantics on the DxgkDdiRecommendVidPnTopology Learn page
/// ("has no recommendation"; OS then uses hFallbackTopology);
/// numeric value corroborated by public NTSTATUS mirrors
/// (winapi docs.rs `ntstatus`, efmsoft error-code index).
const STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY: NtStatusRaw = 0xC01E_031A_u32 as NtStatusRaw;

/// `DxgkDdiRecommendVidPnTopology`. IRQL: PASSIVE_LEVEL [D]
/// (pageable). We do not augment VidPN topologies (no DxgkCb topology
/// building is wired), so the honest documented return is
/// NO_RECOMMENDED, which makes dxgkrnl fall back to
/// hFallbackTopology; the previous unconditional SUCCESS claimed an
/// augmentation that never happened.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_recommend_vid_pn_topology(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGKARG_RECOMMENDVIDPNTOPOLOGY is the
    // pinned 24-byte mirror; read_unaligned is alignment-safe.
    let parsed = unsafe {
        core::ptr::read_unaligned(
            args.cast::<nv_win_abi::wddm_args::DxgkArgRecommendVidPnTopology>(),
        )
    };
    static RECVTOP_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.vid_pn_source_id)
        | ((parsed.request_reason as u64) << 32)
        | ((parsed.fallback_topology != 0) as u64) << 56;
    record_if_changed(
        &RECVTOP_LAST,
        b"KdRecTop",
        key,
        u64::from(parsed.vid_pn_source_id),
        u64::from(parsed.request_reason),
        u64::from(parsed.vid_pn != 0),
        u64::from(parsed.fallback_topology != 0),
    );
    STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY
}
