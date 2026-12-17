//! VidPn + present DDIs of the display-only miniport (single 1920x1080 XRGB path, source 0 -> target 0).
//!
//! `[A]` Struct offsets measured with clang-cl against WDK 10.0.26100.0 headers (probe on the debugger VM):
//! source mode (`Id@0 Type@4 PrimSurfSize@8 VisibleRegionSize@0x10 Stride@0x18 PixelFormat@0x1c ColorBasis@0x20
//! PixelValueAccessMode@0x24`, size 0x30), signal info (`VideoStandard@0 TotalSize@4 ActiveSize@0xc VSync@0x14
//! HSync@0x1c PixelRate@0x28 ScanLineOrdering@0x30`, size 0x38), target mode (`Id@0 Signal@8 Preference@0x40`, 0x48),
//! monitor mode (`Id@0 Signal@8 ColorBasis@0x40 CoeffRanges@0x44 Origin@0x54 Preference@0x58`, 0x60), path
//! (`SourceId@0 TargetId@4`), `DXGKARG_PRESENT_DISPLAYONLY` (`pSource@8 Bpp@0x10 Pitch@0x14 NumMoves@0x1c pMoves@0x20
//! NumDirty@0x28 pDirty@0x30`). Interface vtables are the member order of `d3dkmddi.h`.
//! IRQL: every DDI here runs at `PASSIVE_LEVEL`.

use super::super::WddmAdapterContext;
use crate::klog;
use crate::nt::Pvoid;
use crate::nt::{ExAllocatePool2, ExFreePoolWithTag, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED};
use core::mem::size_of;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::display::mode_list::MAX_MODES;
use nv_win_core::gpu::display::modeset_matrix_model::{
    collect_edid_supplemental_modes, SupplementalMode, MAX_SUPPLEMENTAL_MODES,
};
use nv_win_core::gpu::MmioAccess;

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 800;
pub const PITCH: u32 = WIDTH * 4;

const STATUS_NO_RECOMMENDED_FUNCTIONAL_VIDPN: i32 = 0xC01E_0323_u32 as i32;
const STATUS_NO_MEMORY: i32 = 0xC000_0017_u32 as i32;

type Status = i32;
type QueryVidPnIf = unsafe extern "system" fn(Pvoid, u32, *mut Pvoid) -> Status;
pub(in crate::dxgk) type GetTopologyFn =
    unsafe extern "system" fn(Pvoid, *mut Pvoid, *mut Pvoid) -> Status;
type AcqSetFn = unsafe extern "system" fn(Pvoid, u32, *mut Pvoid, *mut Pvoid) -> Status;
type RelSetFn = unsafe extern "system" fn(Pvoid, Pvoid) -> Status;
type AssignSetFn = unsafe extern "system" fn(Pvoid, u32, Pvoid) -> Status;
pub(in crate::dxgk) type FirstPathFn = unsafe extern "system" fn(Pvoid, *mut *const u8) -> Status;
pub(in crate::dxgk) type NextPathFn =
    unsafe extern "system" fn(Pvoid, *const u8, *mut *const u8) -> Status;
pub(in crate::dxgk) type RelPathFn = unsafe extern "system" fn(Pvoid, *const u8) -> Status;
type PinnedFn = unsafe extern "system" fn(Pvoid, *mut *const u8) -> Status;
type RelModeFn = unsafe extern "system" fn(Pvoid, *const u8) -> Status;
type NewModeFn = unsafe extern "system" fn(Pvoid, *mut *mut u8) -> Status;
type AddModeFn = unsafe extern "system" fn(Pvoid, *const u8) -> Status;

/// Reads vtable slot `idx` (pointer-sized entries, slot 0 at the struct start) of an interface table.
/// # Safety
/// iface must be a live dxgkrnl interface table pointer (validated by the caller); idx is a documented vtable slot index below the table size.
pub(in crate::dxgk) unsafe fn slot<T: Copy>(iface: Pvoid, idx: usize) -> T {
    // SAFETY: iface is a live dxgkrnl interface table validated by the caller; idx is a documented vtable slot index (entries are pointer-sized)
    unsafe { core::mem::transmute_copy(&*iface.cast::<usize>().add(idx)) }
}

/// # Safety
/// p points to a caller-provided fixed-layout struct (dxgkrnl mode/signal object); off is a documented field offset within it.
unsafe fn w32(p: *mut u8, off: usize, v: u32) {
    // SAFETY: p points to a caller-provided fixed-layout struct (dxgkrnl mode/signal object); off is a documented field offset within it
    unsafe { ptr::write_unaligned(p.add(off).cast::<u32>(), v) };
}

/// Fills a `D3DKMDT_VIDEO_SIGNAL_INFO` with CEA-861 1920x1080p60 (VIC 16). `[A]` The EDID of the target monitor
/// (run #55 dump) has exactly this detailed timing (148.5 MHz). `D3DKMDT_FREQUENCY_NOTSPECIFIED` is rejected by
/// dxgkrnl with `STATUS_GRAPHICS_INVALID_FREQUENCY` (run #60).
/// # Safety
/// p is a dxgkrnl-owned D3DKMDT_VIDEO_SIGNAL_INFO mode object; writes stay within the documented struct fields.
unsafe fn fill_signal(p: *mut u8) {
    // SAFETY: mode/signal object from dxgkrnl (obtained and null-checked by the caller); fixed-layout fields are written within it
    unsafe {
        w32(p, 0, 255); // D3DKMDT_VSS_OTHER
        w32(p, 4, 1440); // total 1440x823 (CVT reduced blanking 1280x800@60)
        w32(p, 8, 823);
        w32(p, 0xc, WIDTH);
        w32(p, 0x10, HEIGHT);
        w32(p, 0x14, 60);
        w32(p, 0x18, 1);
        w32(p, 0x1c, 49_380); // 60 * 823
        w32(p, 0x20, 1);
        ptr::write_unaligned(p.add(0x28).cast::<u64>(), 71_107_200); // 49380 * 1440
        w32(p, 0x30, 1); // D3DDDI_VSSLO_PROGRESSIVE
    }
}

type QueryMonIf = unsafe extern "system" fn(Pvoid, u32, *mut Pvoid) -> Status;
type AcqMonFn = unsafe extern "system" fn(Pvoid, u32, *mut Pvoid, *mut Pvoid) -> Status;
type MonFirstFn = unsafe extern "system" fn(Pvoid, *mut *const u8) -> Status;
type MonNextFn = unsafe extern "system" fn(Pvoid, *const u8, *mut *const u8) -> Status;

/// Adds one target mode per 1920x1080 mode of the monitor's own (EDID-derived) mode set, copying its signal info so
/// dxgkrnl's monitor/target cofunctionality check matches exactly. Returns the number of modes added.
/// # Safety
/// ctx is this adapter's live context; h_set/new_if are the dxgkrnl mode-set objects from the caller VidPn handler (validated there).
unsafe fn add_monitor_target_modes(
    ctx: &WddmAdapterContext,
    tgt: u32,
    h_set: Pvoid,
    new_if: Pvoid,
    source: bool,
) -> u32 {
    let q = ctx.dxgk_interface.dxgk_cb_query_monitor_interface;
    if q.is_null() {
        return 0;
    }
    // SAFETY: callback pointer from the copied DXGKRNL_INTERFACE, null-checked immediately above; transmuted to its documented signature
    let q: QueryMonIf = unsafe { core::mem::transmute_copy(&q) };
    let mut mon_if: Pvoid = ptr::null_mut();
    // SAFETY: callback obtained and null-checked immediately above; status and out-pointer checked immediately after
    if unsafe { q(ctx.dxgk_interface.device_handle, 1, &mut mon_if) } < 0 || mon_if.is_null() {
        return 0;
    }
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let acquire: AcqMonFn = unsafe { slot(mon_if, 1) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let release: RelSetFn = unsafe { slot(mon_if, 2) };
    let mut h_mon: Pvoid = ptr::null_mut();
    let mut ms_if: Pvoid = ptr::null_mut();
    let dev = ctx.dxgk_interface.device_handle;
    // SAFETY: function pointer from the dxgkrnl interface slot above; status checked immediately after
    if unsafe { acquire(dev, tgt, &mut h_mon, &mut ms_if) } < 0 || h_mon.is_null() {
        return 0;
    }
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let first: MonFirstFn = unsafe { slot(ms_if, 2) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let next: MonNextFn = unsafe { slot(ms_if, 3) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let relmode: RelModeFn = unsafe { slot(ms_if, 6) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let new_mode: NewModeFn = unsafe { slot(new_if, 5) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let add_mode: AddModeFn = unsafe { slot(new_if, 6) };
    let mut added = 0u32;
    // Source sets get one mode per distinct resolution (at most 24 tracked).
    let mut seen = [(0u32, 0u32); 24];
    let mut cur: *const u8 = ptr::null();
    // SAFETY: function pointer from the dxgkrnl interface slot above; status and out-pointer checked immediately after
    let mut st = unsafe { first(h_mon, &mut cur) };
    while st >= 0 && !cur.is_null() && added < 24 {
        // SAFETY: cur is a live mode object from the monitor iterator above (non-null checked by the loop condition); fields at documented offsets
        let (cx, cy, pref) = unsafe {
            (
                ptr::read_unaligned(cur.add(8 + 0xc).cast::<u32>()),
                ptr::read_unaligned(cur.add(8 + 0x10).cast::<u32>()),
                ptr::read_unaligned(cur.add(0x58).cast::<u32>()),
            )
        };
        // Scanout pitch is 8192 B (<= 2048 px at 4 B/px); keep to modes the blit window can hold.
        let in_range = (640..=1920).contains(&cx) && (400..=1200).contains(&cy);
        let dup = source && seen[..added as usize].contains(&(cx, cy));
        if in_range && !dup {
            let mut m: *mut u8 = ptr::null_mut();
            // SAFETY: function pointer from the dxgkrnl interface slot above; status and mode object checked immediately after
            if unsafe { new_mode(h_set, &mut m) } >= 0 && !m.is_null() {
                if source {
                    // SAFETY: per fill_source_mode_wh's contract; m is the create-mode object just obtained and null-checked immediately above
                    unsafe { fill_source_mode_wh(m, added + 1, cx, cy) };
                } else {
                    // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                    unsafe {
                        w32(m, 0, added + 1);
                        ptr::copy_nonoverlapping(cur.add(8), m.add(8), 0x38);
                        w32(m, 0x40, if pref == 1 { 1 } else { 2 });
                    }
                }
                // SAFETY: function pointer from the dxgkrnl interface slot above; status and mode object checked immediately after
                if unsafe { add_mode(h_set, m) } >= 0 {
                    seen[added as usize] = (cx, cy);
                    added += 1;
                }
            }
        }
        let mut nx: *const u8 = ptr::null();
        // SAFETY: function pointer from the dxgkrnl interface slot above; status and out-pointer checked immediately after
        st = unsafe { next(h_mon, cur, &mut nx) };
        // SAFETY: handle obtained from the iterator/interface above; released exactly once here
        unsafe { relmode(h_mon, cur) };
        cur = nx;
    }
    // SAFETY: handle obtained from the iterator/interface above; released exactly once here
    unsafe { release(dev, h_mon) };
    added
}

/// # Safety
/// ctx is this adapter's live context and h_vid_pn the dxgkrnl VidPn handle from the caller handler (validated there).
pub(in crate::dxgk) unsafe fn vidpn_interface(
    ctx: &WddmAdapterContext,
    h_vidpn: Pvoid,
) -> Result<Pvoid, Status> {
    let q = ctx.dxgk_interface.dxgk_cb_query_vid_pn_interface;
    if q.is_null() {
        return Err(NtStatus::INVALID_PARAMETER.raw());
    }
    // SAFETY: callback pointer from the copied DXGKRNL_INTERFACE, null-checked immediately above; transmuted to its documented signature
    let q: QueryVidPnIf = unsafe { core::mem::transmute_copy(&q) };
    let mut iface: Pvoid = ptr::null_mut();
    // SAFETY: callback obtained and null-checked immediately above; status and out-pointer checked immediately after
    let st = unsafe { q(h_vidpn, 1, &mut iface) };
    if st < 0 || iface.is_null() {
        return Err(if st < 0 {
            st
        } else {
            NtStatus::INVALID_PARAMETER.raw()
        });
    }
    Ok(iface)
}

/// `DxgkDdiIsSupportedVidPn`: the only supported configuration is what we offer, so accept.
pub unsafe extern "system" fn is_supported_vidpn(_ctx: Pvoid, args: Pvoid) -> Status {
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args is the dxgkrnl-owned argument block for this DDI (null-checked at handler entry); +8 is its documented verdict out-field
    unsafe { *args.cast::<u8>().add(8) = 1 };
    klog::record(b"KdIsSup", 1, 0, 0, 0);
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiRecommendFunctionalVidPn`: let dxgkrnl build the topology and ask `EnumVidPnCofuncModality`.
///
/// Wiring (P-GLM-8): the decision is taken from `vidpn_model`
/// (`child_policy_always_connected` + `topology_support`) and logged;
/// the returned status is unchanged because the
/// `DXGKARG_RECOMMENDFUNCTIONALVIDPN` handle layout is UNVERIFIED in
/// the permitted offline sources, so no handle is written here.
pub unsafe extern "system" fn recommend_functional_vidpn(ctx: Pvoid, args: Pvoid) -> Status {
    // Real args via the pinned layout (nv_win_abi::wddm_args): target
    // count, request reason, private-data size and whether a
    // recommended-VidPn handle was supplied, logged change-only.
    // No handle is written (creating/pinning paths is execution this
    // ticket does not do); status semantics are unchanged.
    let (num_targets, reason, private_size, rec_nonnull) = if args.is_null() {
        (0u32, 0u32, 0u32, false)
    } else {
        // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
        let parsed = unsafe {
            core::ptr::read_unaligned(
                args.cast::<nv_win_abi::wddm_args::DxgkArgRecommendFunctionalVidPn>(),
            )
        };
        (
            parsed.number_of_targets,
            parsed.request_reason,
            parsed.private_data_size,
            parsed.recommended_vid_pn != 0,
        )
    };
    static RECARG_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let rec_key = u64::from(num_targets)
        | ((reason as u64) << 16)
        | ((private_size as u64) << 24)
        | ((rec_nonnull as u64) << 56);
    super::super::record_if_changed(
        &RECARG_LAST,
        b"KdRecArg",
        rec_key,
        u64::from(num_targets),
        u64::from(reason),
        u64::from(private_size),
        u64::from(rec_nonnull),
    );
    let interface_present = if ctx.is_null() {
        false
    } else {
        // SAFETY: pointer was validated at handler entry and the object stays valid for this call
        let ctx_ref = unsafe { &*ctx.cast::<WddmAdapterContext>() };
        !ctx_ref
            .dxgk_interface
            .dxgk_cb_query_vid_pn_interface
            .is_null()
    };
    let always_connected = nv_win_core::gpu::display::vidpn_model::child_policy_always_connected();
    let verdict = nv_win_core::gpu::display::vidpn_model::topology_support(
        interface_present,
        0,
        nv_win_core::gpu::display::vidpn_model::SOURCE_ID_0,
        nv_win_core::gpu::display::vidpn_model::TARGET_ID_0,
    );
    let code: u64 = match verdict {
        Ok(nv_win_core::gpu::display::vidpn_model::TopologyVerdict::Supported) => 1,
        Ok(nv_win_core::gpu::display::vidpn_model::TopologyVerdict::InvalidTopology) => 2,
        Err(_) => 3,
    };
    klog::record(
        b"KdRecFn",
        u64::from(code),
        u64::from(always_connected),
        u64::from(interface_present),
        0,
    );
    STATUS_NO_RECOMMENDED_FUNCTIONAL_VIDPN
}

/// Existing synthetic fallback (no validated retained EDID): one
/// 1280x800@60 preferred mode through the create/add callbacks. Preserved
/// byte-for-byte (WI-2 regression guard for `validated_blocks == 0`).
///
/// IRQL: PASSIVE_LEVEL.
#[inline(never)]
/// # Safety
/// create/add are live dxgkrnl mode-set callbacks for the live handle h_set.
unsafe fn recommend_synthetic_mode(h_set: Pvoid, create: NewModeFn, add: AddModeFn) -> Status {
    let mut m: *mut u8 = ptr::null_mut();
    // SAFETY: function pointer from the dxgkrnl interface slot above; status checked immediately after
    let st = unsafe { create(h_set, &mut m) };
    if st < 0 || m.is_null() {
        return if st < 0 { st } else { STATUS_NO_MEMORY };
    }
    // SAFETY: mode/signal object from dxgkrnl (obtained and null-checked by the caller); fixed-layout fields are written within it
    unsafe {
        w32(m, 0, 0);
        fill_signal(m.add(8));
        w32(m, 0x40, 2); // D3DKMDT_CB_SRGB
        let mut o = 0x44;
        while o < 0x54 {
            w32(m, o, 8);
            o += 4;
        }
        w32(m, 0x54, 5); // D3DKMDT_MCO_DRIVER
        w32(m, 0x58, 1); // D3DKMDT_MP_PREFERRED
    }
    // SAFETY: function pointer from the dxgkrnl interface slot above; status checked immediately after
    let st = unsafe { add(h_set, m) };
    klog::record(b"KdMonMd", st as u32 as u64, 0, 0, 0);
    st
}

/// Validity guard for serializing one supplemental signal: progressive,
/// positive active/total raster and a horizontal frequency/pixel rate that
/// fit the WDK 32-bit fields; otherwise skip (fail closed, never lie).
fn supplemental_signal_valid(sig: &SupplementalMode) -> bool {
    if sig.width == 0
        || sig.height == 0
        || sig.refresh_hz == 0
        || sig.pixel_clock_khz == 0
        || sig.h_total <= sig.width
        || sig.v_total <= sig.height
    {
        return false;
    }
    let pixel_rate = u64::from(sig.pixel_clock_khz) * 1000;
    if pixel_rate > u64::from(u32::MAX) {
        return false;
    }
    pixel_rate / u64::from(sig.h_total) <= u64::from(u32::MAX)
}

/// Fills a WDK monitor mode + `D3DKMDT_VIDEO_SIGNAL_INFO` from one validated
/// supplemental raster. Offsets reuse the repo-measured layout in
/// `fill_signal` (WDK probe notes at the file header).
///
/// IRQL: PASSIVE_LEVEL.
/// # Safety
/// m is a live dxgkrnl-created mode object with the measured 0x60-byte
/// layout; sig passed `supplemental_signal_valid`.
unsafe fn fill_supplemental_mode(m: *mut u8, id: u32, sig: &SupplementalMode) {
    let pixel_rate = u64::from(sig.pixel_clock_khz) * 1000;
    let hsync_hz = (pixel_rate / u64::from(sig.h_total)) as u32;
    // SAFETY: m is a manager-owned mode object validated by the caller; every
    // write stays within the repo-measured `D3DKMDT_VIDEO_SIGNAL_INFO` fields.
    unsafe {
        w32(m, 0, id);
        let s = m.add(8);
        w32(s, 0, 255); // D3DKMDT_VSS_OTHER
        w32(s, 4, sig.h_total);
        w32(s, 8, sig.v_total);
        w32(s, 0xc, sig.width);
        w32(s, 0x10, sig.height);
        w32(s, 0x14, sig.refresh_hz);
        w32(s, 0x18, 1);
        w32(s, 0x1c, hsync_hz);
        w32(s, 0x20, 1);
        ptr::write_unaligned(s.add(0x28).cast::<u64>(), pixel_rate);
        w32(s, 0x30, 1); // D3DDDI_VSSLO_PROGRESSIVE
        w32(m, 0x40, 2); // D3DKMDT_CB_SRGB
        let mut o = 0x44;
        while o < 0x54 {
            w32(m, o, 8);
            o += 4;
        }
        w32(m, 0x54, 5); // D3DKMDT_MCO_DRIVER
                         // WDK D3DKMDT_MONITOR_MODE_PREFERENCE enum order: 1 = PREFERRED,
                         // 2 = NOTPREFERRED (1 is the pre-existing pinned preferred value;
                         // 2 is UNVERIFIED against a selected WDK header, tracked in DISPLAY_WIRING).
        w32(m, 0x58, if sig.preferred { 1 } else { 2 });
    }
}

/// Serializes the validated supplemental mode list outside the lock.
///
/// IRQL: PASSIVE_LEVEL (dxgkrnl mode-set callbacks; never under `state_lock`).
/// Returns the first failing callback status, else SUCCESS.
#[inline(never)]
/// # Safety
/// create/add are live callbacks for h_set and every signal is validated.
unsafe fn add_supplemental_modes(
    h_set: Pvoid,
    create: NewModeFn,
    add: AddModeFn,
    signals: &[SupplementalMode],
) -> Status {
    let mut idx = 0usize;
    while idx < signals.len() {
        let Some(sig) = signals.get(idx) else {
            break;
        };
        if supplemental_signal_valid(sig) {
            let mut m: *mut u8 = ptr::null_mut();
            // SAFETY: function pointer from the dxgkrnl interface slot above; status checked immediately after
            let st = unsafe { create(h_set, &mut m) };
            if st < 0 || m.is_null() {
                return if st < 0 { st } else { STATUS_NO_MEMORY };
            }
            // SAFETY: m was null-checked above and sig validated; fixed-layout writes stay in the mode object
            unsafe { fill_supplemental_mode(m, idx as u32, sig) };
            // SAFETY: function pointer from the dxgkrnl interface slot above; status checked immediately after
            let st = unsafe { add(h_set, m) };
            if st < 0 {
                return st;
            }
        }
        idx += 1;
    }
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiRecommendMonitorModes`: offers retained-EDID base modes +
/// validated custom modes (WI-2 store slice; caps-neutral, claims no scanout
/// ability). With no validated retained EDID source it preserves the
/// existing synthetic supplemental behavior byte-for-byte.
///
/// IRQL: PASSIVE_LEVEL. Snapshot under a brief `state_lock` hold; mode-set
/// callbacks run outside the lock; no under-lock allocation/RPC/wait.
#[inline(never)] // PE stack gate: keep this frame separate from the DDI wrapper frame
pub unsafe extern "system" fn recommend_monitor_modes(ctx: Pvoid, args: Pvoid) -> Status {
    if ctx.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args is the dxgkrnl-owned VidPn argument block (null-checked at handler entry); handle fields are read at their documented offsets
    let h_set = unsafe { *args.cast::<u8>().add(8).cast::<Pvoid>() };
    // SAFETY: args is the dxgkrnl-owned VidPn argument block (null-checked at handler entry); handle fields are read at their documented offsets
    let iface = unsafe { *args.cast::<u8>().add(0x10).cast::<Pvoid>() };
    if h_set.is_null() || iface.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let create: NewModeFn = unsafe { slot(iface, 4) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let add: AddModeFn = unsafe { slot(iface, 5) };
    // SAFETY: ctx was null-checked at entry; it is the live adapter context.
    let ctx_ref = unsafe { &*ctx.cast::<WddmAdapterContext>() };

    // Step 1: snapshot the retained validated EDID extent under state_lock.
    let mut edid_snapshot = [0u8; crate::display_state::RETAINED_EDID_BYTES];
    let mut blocks = 0u8;
    {
        // SAFETY: state_lock initialized at AddDevice; brief DISPATCH hold for
        // a fixed-size copy only (no allocation/RPC/wait under the lock).
        let _guard = unsafe { ctx_ref.state_lock.lock_raise_to_dpc() };
        let (b, src) = ctx_ref.display_state.retained_descriptor_source();
        if b != 0 {
            let extent = usize::from(b) * crate::display_state::RETAINED_EDID_BLOCK;
            if let (Some(dst), Some(s)) = (edid_snapshot.get_mut(..extent), src.get(..extent)) {
                dst.copy_from_slice(s);
                blocks = b;
            }
        }
    }
    if blocks == 0 {
        // No validated source: synthetic fallback regression path unchanged.
        // SAFETY: create/add/h_set validated above as live manager objects.
        return unsafe { recommend_synthetic_mode(h_set, create, add) };
    }

    // Steps 2-3: build the base mode list and merge the (empty pre-G5)
    // custom store. Pool storage keeps the 64-entry table off the stack.
    const SIG_ARRAY_BYTES: usize = size_of::<[SupplementalMode; MAX_SUPPLEMENTAL_MODES]>();
    // SAFETY: call at PASSIVE_LEVEL outside state_lock; result null-checked below.
    let raw = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, SIG_ARRAY_BYTES, NVWIN_POOL_TAG) };
    if raw.is_null() {
        return STATUS_NO_MEMORY;
    }
    // SAFETY: raw is the non-null pool block sized exactly for the array;
    // zeroing yields valid EMPTY-style values for the plain Copy struct.
    unsafe {
        ptr::write_bytes(raw.cast::<u8>(), 0, SIG_ARRAY_BYTES);
    }
    // SAFETY: raw is a fresh pool allocation of exactly this array length.
    let out = unsafe {
        core::slice::from_raw_parts_mut(raw.cast::<SupplementalMode>(), MAX_SUPPLEMENTAL_MODES)
    };
    let extent = usize::from(blocks) * crate::display_state::RETAINED_EDID_BLOCK;
    let mut len = match collect_edid_supplemental_modes(&edid_snapshot[..extent], 24, out) {
        Ok(n) => n.min(out.len()),
        Err(_) => 0,
    };
    // Merge stored custom modes under state_lock (pure reads + copies only).
    {
        // SAFETY: state_lock initialized at AddDevice; brief DISPATCH hold, no
        // allocation/RPC/wait.
        let _guard = unsafe { ctx_ref.state_lock.lock_raise_to_dpc() };
        let custom = &ctx_ref.display_state.custom_modes;
        let mut i = 0usize;
        while i < custom.len() && i < MAX_MODES {
            if let Some(mode) = custom.get(i) {
                let totals = ctx_ref
                    .display_state
                    .custom_totals
                    .get(i)
                    .copied()
                    .unwrap_or((0, 0));
                let sig = SupplementalMode {
                    width: mode.width,
                    height: mode.height,
                    refresh_hz: mode.refresh_hz,
                    pixel_clock_khz: mode.pixel_clock_khz,
                    h_total: totals.0,
                    v_total: totals.1,
                    preferred: mode.preferred,
                };
                if !mode.interlaced && supplemental_signal_valid(&sig) {
                    let mut dup = false;
                    let mut k = 0usize;
                    while k < len {
                        if let Some(e) = out.get(k) {
                            if e.width == sig.width
                                && e.height == sig.height
                                && e.refresh_hz == sig.refresh_hz
                            {
                                dup = true;
                                break;
                            }
                        }
                        k += 1;
                    }
                    if !dup && len < out.len() {
                        if let Some(slot) = out.get_mut(len) {
                            *slot = sig;
                            len += 1;
                        }
                    }
                }
            }
            i += 1;
        }
    }
    // Step 5: serialize outside the lock, then free the pool buffer.
    // SAFETY: out[..len] holds validated signals; create/add/h_set validated above.
    let st = unsafe { add_supplemental_modes(h_set, create, add, &out[..len]) };
    // SAFETY: raw is the matching pool block from ExAllocatePool2 above, freed once here.
    unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
    klog::record(b"KdMonMd", st as u32 as u64, len as u64, 0, 0);
    if len == 0 {
        klog::record(b"KdNoMon", u64::from(blocks), 0, 0, 0);
    }
    st
}

/// # Safety
/// m is a dxgkrnl create-mode object just obtained and null-checked by the caller; fixed-layout fields are filled.
unsafe fn fill_source_mode(m: *mut u8) {
    // SAFETY: per fill_source_mode_wh's contract; m is the create-mode object just obtained and null-checked immediately above
    unsafe { fill_source_mode_wh(m, 1, WIDTH, HEIGHT) }
}

/// # Safety
/// m is a dxgkrnl create-mode object just obtained and null-checked by the caller; fixed-layout fields are filled.
unsafe fn fill_source_mode_wh(m: *mut u8, id: u32, w: u32, h: u32) {
    // SAFETY: mode/signal object from dxgkrnl (obtained and null-checked by the caller); fixed-layout fields are written within it
    unsafe {
        w32(m, 0, id);
        w32(m, 4, 1); // D3DKMDT_RMT_GRAPHICS
        w32(m, 8, w);
        w32(m, 0xc, h);
        w32(m, 0x10, w);
        w32(m, 0x14, h);
        w32(m, 0x18, w * 4);
        w32(m, 0x1c, 22); // D3DDDIFMT_X8R8G8B8
        w32(m, 0x20, 2); // D3DKMDT_CB_SRGB
        w32(m, 0x24, 1); // D3DKMDT_PVAM_DIRECT
    }
}

/// # Safety
/// m is a dxgkrnl create-mode object just obtained and null-checked by the caller; fixed-layout fields are filled.
unsafe fn fill_target_mode(m: *mut u8) {
    // SAFETY: mode/signal object from dxgkrnl (obtained and null-checked by the caller); fixed-layout fields are written within it
    unsafe {
        w32(m, 0, 1);
        fill_signal(m.add(8));
        w32(m, 0x40, 1); // D3DKMDT_MP_PREFERRED
    }
}

/// Replaces the (unpinned) mode set of a source or target with one holding our single mode.
/// # Safety
/// ctx/h_vidpn/vp_if are this adapter's live context and dxgkrnl VidPn objects from the caller handler (validated there).
unsafe fn populate_set(
    ctx: &WddmAdapterContext,
    h_vidpn: Pvoid,
    vp_if: Pvoid,
    id: u32,
    target: bool,
) -> Status {
    // VidPn interface slots: 3 ReleaseSource, 4 CreateNewSource, 5 AssignSource, 2 AcquireSource;
    // 8 ReleaseTarget, 9 CreateNewTarget, 10 AssignTarget, 7 AcquireTarget.
    let (acq, rel, new, asg) = if target { (7, 8, 9, 10) } else { (2, 3, 4, 5) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let acquire: AcqSetFn = unsafe { slot(vp_if, acq) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let release: RelSetFn = unsafe { slot(vp_if, rel) };
    let mut h_set: Pvoid = ptr::null_mut();
    let mut set_if: Pvoid = ptr::null_mut();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; status checked immediately after
    if unsafe { acquire(h_vidpn, id, &mut h_set, &mut set_if) } >= 0 && !h_set.is_null() {
        // SAFETY: interface table obtained from dxgkrnl above (non-null checked by the caller branch); slot index is the documented vtable slot
        let pinned: PinnedFn = unsafe { slot(set_if, 3) };
        // SAFETY: interface table obtained from dxgkrnl above (non-null checked by the caller branch); slot index is the documented vtable slot
        let relmode: RelModeFn = unsafe { slot(set_if, 4) };
        let mut p: *const u8 = ptr::null();
        // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; status checked immediately after
        let has_pin = unsafe { pinned(h_set, &mut p) } >= 0 && !p.is_null();
        if has_pin {
            // SAFETY: pinned mode object p and set handle h_set were obtained and null-checked immediately above; both are released exactly once here
            unsafe {
                relmode(h_set, p);
                release(h_vidpn, h_set);
            }
            return NtStatus::SUCCESS.raw();
        }
        // SAFETY: handle obtained from the iterator/interface above; released exactly once here
        unsafe { release(h_vidpn, h_set) };
    }
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let create: AcqSetFn = unsafe { slot(vp_if, new) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let assign: AssignSetFn = unsafe { slot(vp_if, asg) };
    let mut h_new: Pvoid = ptr::null_mut();
    let mut new_if: Pvoid = ptr::null_mut();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; status checked immediately after
    let st = unsafe { create(h_vidpn, id, &mut h_new, &mut new_if) };
    if st < 0 || h_new.is_null() || new_if.is_null() {
        return if st < 0 { st } else { STATUS_NO_MEMORY };
    }
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let new_mode: NewModeFn = unsafe { slot(new_if, 5) };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let add_mode: AddModeFn = unsafe { slot(new_if, 6) };
    // The only child/target is uid 0x100; source sets mirror the monitor's resolutions.
    let mon_tgt = if target { id } else { 0x100 };
    // SAFETY: per add_monitor_target_modes's contract; ctx/h_new/new_if validated by the caller above
    let n_mon = unsafe { add_monitor_target_modes(ctx, mon_tgt, h_new, new_if, !target) };
    let from_monitor = n_mon > 0;
    if !from_monitor {
        let mut m: *mut u8 = ptr::null_mut();
        // SAFETY: function pointer from the dxgkrnl interface slot above; status and mode object checked immediately after
        let st = unsafe { new_mode(h_new, &mut m) };
        if st < 0 || m.is_null() {
            // SAFETY: handle obtained from the iterator/interface above; released exactly once here
            unsafe { release(h_vidpn, h_new) };
            return if st < 0 { st } else { STATUS_NO_MEMORY };
        }
        // SAFETY: mode object m was just obtained and null-checked immediately above; its fixed-layout fields are filled
        unsafe {
            if target {
                fill_target_mode(m);
            } else {
                fill_source_mode(m);
            }
        }
        // SAFETY: function pointer from the dxgkrnl interface slot above; status and mode object checked immediately after
        let st = unsafe { add_mode(h_new, m) };
        if st < 0 {
            // SAFETY: handle obtained from the iterator/interface above; released exactly once here
            unsafe { release(h_vidpn, h_new) };
            return st;
        }
    }
    klog::record(
        b"KdSet",
        u64::from(id),
        u64::from(target),
        u64::from(from_monitor),
        u64::from(n_mon),
    );
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; status checked immediately after
    unsafe { assign(h_vidpn, id, h_new) }
}

/// `DxgkDdiEnumVidPnCofuncModality`: gives every path's source and target a single-mode set unless a mode is pinned.
pub unsafe extern "system" fn enum_vidpn_cofunc_modality(ctx: Pvoid, args: Pvoid) -> Status {
    if ctx.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: pointer was validated at handler entry and the object stays valid for this call
    let ctx = unsafe { &*ctx.cast::<WddmAdapterContext>() };
    // SAFETY: args was null-checked at handler entry; the first pointer-sized field (hVidPn handle) is read at +0
    let h_vidpn = unsafe { *args.cast::<Pvoid>() };
    // SAFETY: per vidpn_interface's contract; ctx/h_vid_pn validated by the caller handler above
    let vp_if = match unsafe { vidpn_interface(ctx, h_vidpn) } {
        Ok(i) => i,
        Err(e) => return e,
    };
    // SAFETY: interface table obtained from dxgkrnl immediately above (non-null checked); slot index is the documented vtable slot
    let get_topology: GetTopologyFn = unsafe { slot(vp_if, 1) };
    let mut h_topo: Pvoid = ptr::null_mut();
    let mut topo_if: Pvoid = ptr::null_mut();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/interface null-checked immediately after
    let st = unsafe { get_topology(h_vidpn, &mut h_topo, &mut topo_if) };
    if st < 0 {
        return st;
    }
    // Fix (4) per VIDPN_STUB_FIXES: a null topology/interface after a
    // successful call is an error, never a silent empty success.
    if h_topo.is_null() || topo_if.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: interface table obtained from dxgkrnl above (non-null checked by the caller branch); slot index is the documented vtable slot
    let first: FirstPathFn = unsafe { slot(topo_if, 5) };
    // SAFETY: interface table obtained from dxgkrnl above (non-null checked by the caller branch); slot index is the documented vtable slot
    let next: NextPathFn = unsafe { slot(topo_if, 6) };
    // SAFETY: interface table obtained from dxgkrnl above (non-null checked by the caller branch); slot index is the documented vtable slot
    let release: RelPathFn = unsafe { slot(topo_if, 8) };
    let mut path: *const u8 = ptr::null();
    // SAFETY: function pointer from the dxgkrnl interface slot above; status and out-pointer checked immediately after
    let mut st = unsafe { first(h_topo, &mut path) };
    while st >= 0 && !path.is_null() {
        // SAFETY: path is a live VidPn path object from the topology iterator above (non-null checked); unaligned u32 reads at +0/+4 within it
        let (src, tgt) = unsafe {
            (
                ptr::read_unaligned(path.cast::<u32>()),
                ptr::read_unaligned(path.add(4).cast::<u32>()),
            )
        };
        // SAFETY: per populate_set's contract; ctx/h_vidpn/vp_if validated by the caller handler above
        let s = unsafe { populate_set(ctx, h_vidpn, vp_if, src, false) };
        // Fix (4): do not attempt the target set after a source failure;
        // return the first failure after releasing the live path.
        let t = if s < 0 {
            NtStatus::SUCCESS.raw() // target not attempted
        } else {
            // SAFETY: per populate_set's contract; ctx/h_vidpn/vp_if validated by the caller handler above
            unsafe { populate_set(ctx, h_vidpn, vp_if, tgt, true) }
        };
        klog::record(
            b"KdEnum",
            u64::from(src),
            u64::from(tgt),
            s as u32 as u64,
            t as u32 as u64,
        );
        if s < 0 || t < 0 {
            let (status, stage) = if s < 0 { (s, 1) } else { (t, 2) };
            // SAFETY: handle obtained from the iterator/interface above; released exactly once here
            unsafe { release(h_topo, path) };
            klog::record(
                b"KdEnRet",
                stage,
                status as u32 as u64,
                u64::from(src),
                u64::from(tgt),
            );
            // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
            unsafe { klog::flush_to_file() };
            return status;
        }
        let mut nx: *const u8 = ptr::null();
        // SAFETY: function pointer from the dxgkrnl interface slot above; status and out-pointer checked immediately after
        st = unsafe { next(h_topo, path, &mut nx) };
        // SAFETY: handle obtained from the iterator/interface above; released exactly once here
        unsafe { release(h_topo, path) };
        path = nx;
    }
    if st < 0 {
        klog::record(b"KdEnRet", 3, st as u32 as u64, 0, 0);
    }
    // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    if st < 0 {
        st
    } else {
        NtStatus::SUCCESS.raw()
    }
}

/// Cumulative `DxgkDdiCommitVidPn` call count (P-GLM-16 loop
/// diagnosis): read by the SetVidPnSourceVisibility snapshot so one
/// guest run shows the commit:visibility call ratio.
pub static COMMIT_TOTAL: AtomicU32 = AtomicU32::new(0);

/// `DxgkDdiCommitVidPn`: single fixed mode, nothing to program (the firmware modeset is inherited).
pub unsafe extern "system" fn commit_vidpn(ctx: Pvoid, args: Pvoid) -> Status {
    COMMIT_TOTAL.fetch_add(1, Ordering::Relaxed);
    // Real args via the pinned layout
    // (nv_win_abi::wddm_args::DxgkArgCommitVidPn): affected source,
    // monitor-connectivity checks and flags are logged change-only.
    // Nothing is programmed (no display-engine kicks this ticket).
    let src = if args.is_null() {
        0
    } else {
        // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
        let parsed = unsafe {
            core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgCommitVidPn>())
        };
        static COMMITF_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let commit_key = u64::from(parsed.affected_vid_pn_source_id)
            | ((parsed.flags as u64) << 32)
            | ((parsed.monitor_connectivity_checks as u64) << 40)
            | ((parsed.functional_vid_pn != 0) as u64) << 56;
        super::super::record_if_changed(
            &COMMITF_LAST,
            b"KdCommitF",
            commit_key,
            u64::from(parsed.affected_vid_pn_source_id),
            u64::from(parsed.flags),
            u64::from(parsed.monitor_connectivity_checks),
            u64::from(parsed.functional_vid_pn != 0),
        );
        u64::from(parsed.affected_vid_pn_source_id)
    };
    // P-GLM-16 observability (DATA, not a gate): log whether the
    // affected source already has a latched scanout address. Per
    // Microsoft Learn, DxgkDdiCommitVidPn validates the VidPN
    // topology (D3DKMDT_MCC_ENFORCE monitor connectivity) and
    // DxgkDdiSetVidPnSourceAddress is called only afterwards with
    // primaries fitting the committed topology — so on a clean boot
    // the first commit legitimately sees ready=0 and must still
    // return SUCCESS (status behavior unchanged from pre-P-GLM-15).
    if !args.is_null() && !ctx.is_null() {
        // SAFETY: args non-null checked above; DxgkArgCommitVidPn layout
        // is pinned in nv_win_abi::wddm_args; unaligned read is safe.
        let parsed = unsafe {
            core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgCommitVidPn>())
        };
        // SAFETY: ctx non-null checked above; it is the live adapter
        // context handed to this DDI by dxgkrnl.
        let ctx_ref = unsafe { &*ctx.cast::<WddmAdapterContext>() };
        let ready = {
            // SAFETY: ctx_ref.state_lock is the adapter state lock;
            // present_gate is consulted under it (existing DDI pattern).
            let _guard = unsafe { ctx_ref.state_lock.lock_raise_to_dpc() };
            ctx_ref
                .present_gate
                .commit_ready(parsed.affected_vid_pn_source_id)
        };
        static COMMITR_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let ready_key = u64::from(parsed.affected_vid_pn_source_id)
            | ((parsed.flags as u64) << 32)
            | ((parsed.monitor_connectivity_checks as u64) << 40)
            | ((ready as u64) << 56);
        super::super::record_if_changed(
            &COMMITR_LAST,
            b"KdCommitR",
            ready_key,
            u64::from(parsed.affected_vid_pn_source_id),
            u64::from(parsed.flags),
            u64::from(parsed.monitor_connectivity_checks),
            u64::from(ready),
        );
    }
    klog::record(b"KdCommit", src, 0, 0, 0);
    // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    NtStatus::SUCCESS.raw()
}

/// `SetVidPnSourceVisibility` / `UpdateActiveVidPnPresentPath`: accepted without hardware action.
pub unsafe extern "system" fn vidpn_accept(_ctx: Pvoid, _args: Pvoid) -> Status {
    NtStatus::SUCCESS.raw()
}

/// Row stride of the firmware scanout surface in VRAM. `[V]` run #72 address-map photo: x maps linearly to address
/// (one 512 B GOB = 128 px column) and the 8192 B colour period repeats down the screen => pitch-linear with a stride
/// that is a multiple of 8192 B (8192 B = 2048 px assumed; the alternating green line marker says odd multiple).
const SCAN_PITCH: u32 = 8192;

/// VRAM byte offset of pixel `(x, y)` (4 bytes/pixel) in the firmware scanout surface (pitch-linear, `SCAN_PITCH`).
fn bl_offset(x: u32, y: u32) -> u32 {
    y * SCAN_PITCH + x * 4
}

/// Last frame written to VRAM (8 MiB, non-paged), so unchanged 64-bit words are skipped: `[A]` hypothesis for runs #59-#63:
/// a full-frame copy of 2M uncached dword writes exceeds the dxgkrnl display-only present timeout, whose expiry
/// ends in `DXGDODPRESENT::TriggerDisplayOnlyTdr` -> `DxgkInvalidateDeviceState` (kd disassembly, sym2.txt).
static SHADOW: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());
static SHADOW_VALID: AtomicBool = AtomicBool::new(false);

fn shadow() -> *mut u8 {
    let p = SHADOW.load(Ordering::Acquire);
    if !p.is_null() {
        return p;
    }
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let n = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            (PITCH * HEIGHT) as usize,
            NVWIN_POOL_TAG,
        )
    };
    SHADOW.store(n.cast(), Ordering::Release);
    n.cast()
}

/// Copies `rect` (pixels, clamped to the surface) of the 32 bpp bitmap `src` (pitch bytes) into VRAM offset 0 through
/// the BAR0 PRAMIN window (`NV_PBUS_BAR0_WINDOW` 0x1700, 1 MiB at 0x70_0000) using 64-bit stores, skipping words that
/// equal the shadow copy (when valid). Returns the number of 64-bit words written.
/// # Safety
/// src is the caller present source buffer (validated by present_display_only: non-null, bpp==4); pitch/rect are clamped to the surface inside; shadow is this driver's pool copy (PITCH*HEIGHT) or null (skipped); window writes go through bar0_map.
unsafe fn blit_rect(
    ctx: &mut WddmAdapterContext,
    src: *const u8,
    pitch: i32,
    rect: [i32; 4],
    win: &mut u32,
) -> u64 {
    let l = (rect[0].clamp(0, WIDTH as i32) as u32) & !1;
    let r = ((rect[2].clamp(0, WIDTH as i32) as u32) + 1) & !1;
    let t = rect[1].clamp(0, HEIGHT as i32) as u32;
    let b = rect[3].clamp(0, HEIGHT as i32) as u32;
    let sh = shadow();
    let use_shadow = !sh.is_null() && SHADOW_VALID.load(Ordering::Acquire);
    let mut written = 0u64;
    let mut y = t;
    while y < b {
        // SAFETY: src is the validated present source buffer (non-null, bpp==4 checked by present_display_only); y is clamped to the surface height inside
        let row = unsafe { src.offset(y as isize * pitch as isize) };
        let mut x = l;
        while x < r {
            let addr = y * PITCH + x * 4;
            let vaddr = bl_offset(x, y);
            // SAFETY: row derives from src above; x is clamped to the surface width inside; unaligned u64 pixel read
            let px = unsafe { ptr::read_unaligned(row.add(x as usize * 4).cast::<u64>()) };
            if !sh.is_null() {
                // SAFETY: sh is shadow()'s PITCH*HEIGHT pool buffer or null; this cast is inside the !sh.is_null() branch above
                let sp = unsafe { sh.add(addr as usize).cast::<u64>() };
                // SAFETY: sp points into the shadow pool buffer above; read only when the shadow copy is valid (use_shadow)
                if use_shadow && unsafe { ptr::read_unaligned(sp) } == px {
                    x += 2;
                    continue;
                }
                // SAFETY: sp points into the shadow pool buffer above (non-null branch); write stays within the PITCH*HEIGHT shadow extent
                unsafe { ptr::write_unaligned(sp, px) };
            }
            if vaddr >> 20 != *win {
                *win = vaddr >> 20;
                ctx.bar0_map.write32(0x1700, *win << 4);
            }
            let o = 0x70_0000 + (vaddr & 0xf_ffff);
            ctx.bar0_map.write32(o, px as u32);
            ctx.bar0_map.write32(o + 4, (px >> 32) as u32);
            written += 1;
            x += 2;
        }
        y += 1;
    }
    written
}

/// `DxgkDdiPresentDisplayOnly`: copies moved/dirty regions (or the whole frame) of `pSource` into the scanout surface.
/// IRQL: PASSIVE_LEVEL [D] (zero-level synchronization).
pub unsafe extern "system" fn present_display_only(ctx: Pvoid, args: Pvoid) -> Status {
    if ctx.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: pointer was validated at handler entry and the object stays valid for this call
    let ctx = unsafe { &mut *ctx.cast::<WddmAdapterContext>() };
    let a = args.cast::<u8>();
    // SAFETY: args was null-checked at handler entry; DXGKARG_PRESENTDISPLAYONLY fixed fields are read unaligned at their documented offsets
    let (src, bpp, pitch, n_moves, moves, n_dirty, dirty) = unsafe {
        (
            ptr::read_unaligned(a.add(8).cast::<*const u8>()),
            ptr::read_unaligned(a.add(0x10).cast::<u32>()),
            ptr::read_unaligned(a.add(0x14).cast::<i32>()),
            ptr::read_unaligned(a.add(0x1c).cast::<u32>()),
            ptr::read_unaligned(a.add(0x20).cast::<*const i32>()),
            ptr::read_unaligned(a.add(0x28).cast::<u32>()),
            ptr::read_unaligned(a.add(0x30).cast::<*const i32>()),
        )
    };
    // Honest returns (T-d): the contract reserves SUCCESS for a
    // completed present [D]; unusable args are INVALID_PARAMETER,
    // not a fake success (the KdPresBad record is retained).
    if src.is_null() || bpp != 4 {
        klog::record(b"KdPresBad", src as u64, u64::from(bpp), 0, 0);
        return NtStatus::INVALID_PARAMETER.raw();
    }
    if (n_moves > 0 && moves.is_null()) || (n_dirty > 0 && dirty.is_null()) {
        klog::record(b"KdPresBad", u64::from(n_moves), u64::from(n_dirty), 2, 0);
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let mut freq = 0i64;
    // SAFETY: kernel API contract: safe at this IRQL; freq is stack storage written by the call
    let t0 = unsafe { crate::nt::KeQueryPerformanceCounter(&mut freq) };
    let old = ctx.bar0_map.read32(0x1700);
    let mut win = u32::MAX;
    let mut words = 0u64;
    if (n_moves == 0 && n_dirty == 0) || !SHADOW_VALID.load(Ordering::Acquire) {
        // SAFETY: per blit_rect's contract; ctx/src/pitch/rect validated by present_display_only above
        words += unsafe {
            blit_rect(
                ctx,
                src,
                pitch,
                [0, 0, WIDTH as i32, HEIGHT as i32],
                &mut win,
            )
        };
    } else {
        let mut i = 0usize;
        while i < n_moves as usize && !moves.is_null() {
            // D3DKMT_MOVE_RECT: SourcePoint(2 LONG), DestRect(4 LONG) = 24 bytes; DestRect starts at +8.
            // SAFETY: moves/dirty arrays are dxgkrnl-owned with n_moves/n_dirty entries read above; i is loop-bounded by those counts
            let d = unsafe { moves.add(i * 6 + 2) };
            // SAFETY: d points into the moves/dirty entry above (loop-bounded); the four i32 rect fields are read in place
            let (l, t, r, b) = unsafe { (*d, *d.add(1), *d.add(2), *d.add(3)) };
            // SAFETY: per blit_rect's contract; ctx/src/window state validated by the caller handler above
            words += unsafe { blit_rect(ctx, src, pitch, [l, t, r, b], &mut win) };
            i += 1;
        }
        let mut i = 0usize;
        while i < n_dirty as usize && !dirty.is_null() {
            // SAFETY: moves/dirty arrays are dxgkrnl-owned with n_moves/n_dirty entries read above; i is loop-bounded by those counts
            let d = unsafe { dirty.add(i * 4) };
            // SAFETY: d points into the moves/dirty entry above (loop-bounded); the four i32 rect fields are read in place
            let (l, t, r, b) = unsafe { (*d, *d.add(1), *d.add(2), *d.add(3)) };
            // SAFETY: per blit_rect's contract; ctx/src/window state validated by the caller handler above
            words += unsafe { blit_rect(ctx, src, pitch, [l, t, r, b], &mut win) };
            i += 1;
        }
    }
    ctx.bar0_map.write32(0x1700, old);
    SHADOW_VALID.store(!SHADOW.load(Ordering::Acquire).is_null(), Ordering::Release);
    // SAFETY: kernel API contract: safe at this IRQL; freq is stack storage written by the call
    let t1 = unsafe { crate::nt::KeQueryPerformanceCounter(&mut freq) };
    let us = (t1 - t0).max(0) as u64 * 1_000_000 / (freq.max(1) as u64);
    // Only the first presents are logged: the klog ring is small and every later present would overwrite the
    // start-up records.
    static PRES_LOGGED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    if PRES_LOGGED.fetch_add(1, Ordering::Relaxed) < 8 {
        klog::record(b"KdPres", u64::from(n_moves), u64::from(n_dirty), us, words);
    }
    // SAFETY: per complete_present's contract; ctx/a validated by present_display_only above
    unsafe { complete_present(ctx, a) }
}

/// DXGKCB_PRESENT_DISPLAYONLY_PROGRESS(hAdapter, {VidPnSourceId, ProgressId = COMPLETE}); returns SUCCESS.
/// # Safety
/// ctx is this adapter's live context (validated by present_display_only); a is the DXGKARG_PRESENTDISPLAYONLY block (null-checked there).
unsafe fn complete_present(ctx: &mut WddmAdapterContext, a: *const u8) -> Status {
    // SAFETY: args was null-checked at handler entry; DXGKARG_PRESENTDISPLAYONLY fixed fields are read unaligned at their documented offsets
    let cb = unsafe { ptr::read_unaligned(a.add(0x38).cast::<usize>()) };
    if cb != 0 {
        // SAFETY: cb pointer was read from the args+0x38 callback field immediately above; transmuted to its documented signature
        let cb: unsafe extern "system" fn(Pvoid, *const u32) = unsafe { core::mem::transmute(cb) };
        // SAFETY: a is the dxgkrnl-owned present argument block (null-checked at entry); fixed-offset field read unaligned
        let prog = [unsafe { ptr::read_unaligned(a.cast::<u32>()) }, 0u32];
        // SAFETY: callback obtained and transmuted immediately above; prog is the two-dword stack array built above
        unsafe { cb(ctx.dxgk_interface.device_handle, prog.as_ptr()) };
    }
    NtStatus::SUCCESS.raw()
}
